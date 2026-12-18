import AVFoundation
import Foundation
import MediaPlayer

// AVFoundation only sees a per-track identifier. Rust validates and reads the
// signed URL or private local ID; neither belongs in the player or Now Playing.
private final class AudioStream: NSObject, AVAssetResourceLoaderDelegate {
    private static let readers: OperationQueue = {
        let queue = OperationQueue()
        queue.maxConcurrentOperationCount = 2
        queue.qualityOfService = .userInitiated
        return queue
    }()

    let asset = AVURLAsset(url: URL(string: "groova-audio://local/\(UUID().uuidString).m4a")!)
    private let url: String
    private let length: Int64
    private var pending: [AVAssetResourceLoadingRequest: Operation] = [:]
    private var closed = false

    init(url: String, length: Int64) {
        self.url = url
        self.length = length
        super.init()
        asset.resourceLoader.setDelegate(self, queue: .main)
    }

    func resourceLoader(_ loader: AVAssetResourceLoader,
                        shouldWaitForLoadingOfRequestedResource request: AVAssetResourceLoadingRequest) -> Bool {
        guard !closed, request.request.url == asset.url else { return false }
        if let info = request.contentInformationRequest {
            let types = info.allowedContentTypes ?? []
            guard let type = [AVFileType.m4a.rawValue, AVFileType.mp4.rawValue].first(where: {
                types.isEmpty || types.contains($0)
            }) else { return false }
            info.contentType = type
            info.contentLength = length
            info.isByteRangeAccessSupported = true
            // The initial two-byte probe only tests range support. Rust already
            // knows the size, so don't spend a network round trip on the probe.
            if let data = request.dataRequest, !data.requestsAllDataToEndOfResource,
               data.requestedOffset == 0, data.requestedLength == 2 {
                request.finishLoading()
                return true
            }
        }
        load(request)
        return true
    }

    func resourceLoader(_ loader: AVAssetResourceLoader, didCancel request: AVAssetResourceLoadingRequest) {
        pending.removeValue(forKey: request)?.cancel()
    }

    func close() {
        closed = true
        asset.resourceLoader.setDelegate(nil, queue: nil)
        for (request, operation) in pending {
            operation.cancel()
            if !request.isCancelled { request.finishLoading(with: URLError(.cancelled)) }
        }
        pending.removeAll()
    }

    // Only the blocking range read leaves the main queue. A seek or skip can
    // discard its operation immediately, including while Rust is still reading.
    private func load(_ request: AVAssetResourceLoadingRequest) {
        guard !closed, !request.isCancelled else { return }
        guard let data = request.dataRequest else { return request.finishLoading() }
        guard data.requestedOffset >= 0, data.requestedLength >= 0 else {
            return request.finishLoading(with: URLError(.badServerResponse))
        }
        let start = max(data.currentOffset, data.requestedOffset)
        var remaining = length - start
        if !data.requestsAllDataToEndOfResource {
            remaining = min(remaining, Int64(data.requestedLength) - (start - data.requestedOffset))
        }
        guard remaining > 0 else { return request.finishLoading() }
        let count = Int(min(remaining, 256 * 1024))
        let operation = BlockOperation { [weak self, url] in
            let chunk = Self.read(url, start: UInt64(start), count: count)
            DispatchQueue.main.async { [weak self] in
                guard let self, self.pending.removeValue(forKey: request) != nil,
                      !request.isCancelled else { return }
                guard let chunk else { return request.finishLoading(with: URLError(.cannotLoadFromNetwork)) }
                data.respond(with: chunk)
                self.load(request)
            }
        }
        pending[request] = operation
        Self.readers.addOperation(operation)
    }

    private static func read(_ url: String, start: UInt64, count: Int) -> Data? {
        var bytes = Data(count: count)
        let n = bytes.withUnsafeMutableBytes { (buffer: UnsafeMutableRawBufferPointer) -> Int32 in
            guard let base = buffer.baseAddress else { return -1 }
            return groova_read_range(url, start, UInt32(count), base.assumingMemoryBound(to: UInt8.self))
        }
        guard n > 0, n <= count else { return nil }
        return bytes.prefix(Int(n))
    }
}

private func milliseconds(_ seconds: Double) -> Int64 {
    guard seconds.isFinite, seconds > 0 else { return 0 }
    return Int64(min(seconds * 1000, Double(UInt32.max)).rounded())
}

// The bridge serializes commands on the main queue, independently of UI frames.
final class Playback {
    private enum Intent { case paused, activating, buffering, playing, suspended }
    private static let sessions = DispatchQueue(label: "cc.groova.audio-session")
    private var player: AVPlayer?
    private var stream: AudioStream?
    private var intent = Intent.paused
    private var terminal: String?
    private var loadDeadline: DispatchTime?
    private var resumeAfterInterruption = false
    private var metadata: [String: Any] = [:]
    private var publishedPlaying: Bool?
    private var observers: [NSObjectProtocol] = []
    private var targets: [(MPRemoteCommand, Any)] = []

    deinit { finish() }

    func command(_ action: String, _ value: String, _ extra: String) -> String? {
        switch action {
        case "metadata":
            metadata = [MPMediaItemPropertyTitle: value, MPMediaItemPropertyArtist: extra]
            if let playing = publishedPlaying {
                publishedPlaying = nil
                publish(playing)
            }
        case "play":
            stop()
            guard value.hasPrefix("https://") || value.hasPrefix("groova-local:"),
                  let length = Int64(extra), length > 0 else {
                terminal = "failed"
                return nil
            }
            let source = AudioStream(url: value, length: length)
            stream = source
            let player = AVPlayer(playerItem: AVPlayerItem(asset: source.asset))
            player.allowsExternalPlayback = false
            player.automaticallyWaitsToMinimizeStalling = false
            self.player = player
            if targets.isEmpty { registerControls() }
            publish(false)
            resume(player)
        case "toggle":
            guard let player, terminal == nil else { return nil }
            if intent == .paused {
                resume(player)
            } else {
                intent = .paused
                player.pause()
                publish(false)
            }
        case "seek":
            if let ms = UInt32(value), terminal == nil {
                if intent == .playing { intent = .buffering }
                let time = CMTime(value: Int64(ms), timescale: 1000)
                player?.seek(to: time, toleranceBefore: .zero, toleranceAfter: .zero)
            }
        case "state": return state()
        case "stop": stop()
        case "finish": finish()
        default: break
        }
        return nil
    }

    private func resume(_ player: AVPlayer) {
        intent = .activating
        resumeAfterInterruption = false
        Self.sessions.async { [weak self] in
            let session = AVAudioSession.sharedInstance()
            let active: Bool
            do {
                if session.category != .playback { try session.setCategory(.playback) }
                try session.setActive(true)
                active = true
            } catch { active = false }
            DispatchQueue.main.async { [weak self] in
                guard let self, self.player === player, self.intent == .activating, self.terminal == nil else { return }
                guard active else { self.terminal = "failed"; return }
                self.intent = .buffering
                player.play()
            }
        }
    }

    private func stop() {
        player?.pause()
        publish(false)
        player?.currentItem?.cancelPendingSeeks()
        player?.replaceCurrentItem(with: nil)
        player = nil
        stream?.close()
        stream = nil
        intent = .paused
        terminal = nil
        loadDeadline = nil
        publishedPlaying = nil
        resumeAfterInterruption = false
    }

    // Keep the session and remote targets across the gap while Rust resolves
    // the next track. Only finish relinquishes audio to other apps.
    private func finish() {
        stop()
        metadata.removeAll()
        guard !targets.isEmpty else { return }
        for (command, token) in targets { command.removeTarget(token) }
        targets.removeAll()
        for token in observers { NotificationCenter.default.removeObserver(token) }
        observers.removeAll()
        MPNowPlayingInfoCenter.default().nowPlayingInfo = nil
        Self.sessions.async {
            try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
        }
    }

    private func state() -> String {
        if let terminal { return terminal }
        guard let player, let item = player.currentItem else { return "loading" }
        if player.status == .failed || item.status == .failed { return "failed" }
        if item.status == .readyToPlay {
            // With a custom loader the player cannot predict network throughput.
            // An empty buffer can reset its rate to zero without a user pause.
            if intent == .buffering, player.timeControlStatus == .paused, !item.isPlaybackBufferEmpty {
                player.play()
            }
            if intent == .paused || player.timeControlStatus == .playing {
                let playing = intent != .paused
                if playing { intent = .playing }
                loadDeadline = nil
                publish(playing)
                let position = milliseconds(player.currentTime().seconds)
                let duration = milliseconds(item.duration.seconds)
                return "\(playing ? "playing" : "paused"):\(position):\(duration)"
            }
        }
        publish(false)
        if let loadDeadline {
            if DispatchTime.now() > loadDeadline { return "failed" }
        } else {
            loadDeadline = .now() + 30
        }
        return "loading"
    }

    private func publish(_ playing: Bool) {
        guard let player, publishedPlaying != playing else { return }
        publishedPlaying = playing
        var info = metadata
        info[MPNowPlayingInfoPropertyPlaybackRate] = playing ? 1.0 : 0.0
        info[MPNowPlayingInfoPropertyElapsedPlaybackTime] = Double(milliseconds(player.currentTime().seconds)) / 1000
        if let duration = player.currentItem?.duration.seconds, duration.isFinite, duration > 0 {
            info[MPMediaItemPropertyPlaybackDuration] = duration
        }
        MPNowPlayingInfoCenter.default().nowPlayingInfo = info
    }

    private func registerControls() {
        let center = MPRemoteCommandCenter.shared()
        let commands: [(MPRemoteCommand, String)] = [
            (center.nextTrackCommand, "next"), (center.previousTrackCommand, "previous"),
            (center.playCommand, "resume"), (center.pauseCommand, "pause"),
            (center.togglePlayPauseCommand, "toggle"), (center.stopCommand, "stop"),
            (center.changePlaybackPositionCommand, "seek"),
        ]
        for (command, action) in commands {
            command.isEnabled = true
            let token = command.addTarget { [weak self] event in
                let seconds = (event as? MPChangePlaybackPositionCommandEvent)?.positionTime
                if action == "seek", seconds == nil { return .commandFailed }
                DispatchQueue.main.async { [weak self] in
                    guard let self, !self.targets.isEmpty else { return }
                    self.resumeAfterInterruption = false
                    let toggle = self.intent == .paused && self.player != nil ? "resume" : "pause"
                    groova_control(action == "toggle" ? toggle : action, milliseconds(seconds ?? 0))
                }
                return .success
            }
            targets.append((command, token))
        }
        let names = [AVPlayerItem.didPlayToEndTimeNotification, AVPlayerItem.failedToPlayToEndTimeNotification,
                     AVPlayerItem.playbackStalledNotification, AVPlayerItem.timeJumpedNotification,
                     AVAudioSession.interruptionNotification, AVAudioSession.routeChangeNotification]
        for name in names {
            observers.append(NotificationCenter.default.addObserver(forName: name, object: nil, queue: .main) {
                [weak self] note in self?.handle(note)
            })
        }
    }

    private func handle(_ note: Notification) {
        guard !targets.isEmpty else { return }
        if let item = note.object as? AVPlayerItem {
            guard item === player?.currentItem, terminal == nil else { return }
            switch note.name {
            case AVPlayerItem.didPlayToEndTimeNotification: terminal = "ended"
            case AVPlayerItem.failedToPlayToEndTimeNotification: terminal = "failed"
            case AVPlayerItem.playbackStalledNotification:
                if intent == .playing { intent = .buffering }
            case AVPlayerItem.timeJumpedNotification:
                publishedPlaying = nil
                publish(player?.timeControlStatus == .playing)
            default: break
            }
            return
        }
        let info = note.userInfo
        if note.name == AVAudioSession.routeChangeNotification {
            guard let reason = info?[AVAudioSessionRouteChangeReasonKey] as? UInt,
                  AVAudioSession.RouteChangeReason(rawValue: reason) == .oldDeviceUnavailable else { return }
            resumeAfterInterruption = false
        } else if let type = info?[AVAudioSessionInterruptionTypeKey] as? UInt {
            if AVAudioSession.InterruptionType(rawValue: type) == .ended {
                let options = info?[AVAudioSessionInterruptionOptionKey] as? UInt ?? 0
                if resumeAfterInterruption, AVAudioSession.InterruptionOptions(rawValue: options).contains(.shouldResume) {
                    groova_control("resume", 0)
                }
                resumeAfterInterruption = false
                return
            }
            resumeAfterInterruption = intent == .playing || intent == .buffering
        } else { return }

        // The worker translates pause into toggle. Don't confuse the automatic
        // system pause with acknowledgment of that command.
        guard intent != .paused || player == nil else { return }
        intent = .suspended
        player?.pause()
        publish(false)
        groova_control("pause", 0)
    }
}
