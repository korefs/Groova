import UIKit
import QuartzCore
import UniformTypeIdentifiers

// Run UI work on the main queue, including calls from the Rust playback worker.
// This object is first touched after winit starts UIApplicationMain, never before.
private final class Host: NSObject, UIDocumentPickerDelegate {
    private var picked: String?
    private var pickingPlaylist = false
    static let shared = Host()
    private lazy var playback = Playback()
    private var service: NetService?
    private var query: String?
    private var searchLabel = ""
    private var cancelLabel = ""
    private var closeLabel = ""
    private var retryLabel = ""

    override init() {
        super.init()
        NotificationCenter.default.addObserver(self, selector: #selector(background),
            name: UIApplication.didEnterBackgroundNotification, object: nil)
    }

    @objc private func background() {
        groova_cancel_import()
        service?.stop()
        service = nil
    }

    private var window: UIWindow? {
        // winit 0.30 creates a single application window without a scene delegate.
        UIApplication.shared.windows.first(where: { $0.isKeyWindow })
    }

    private func prompt(_ initial: String, _ hint: String, saving: Bool) {
        guard let root = window?.rootViewController, root.presentedViewController == nil else {
            query = ""
            return
        }
        query = nil
        let alert = UIAlertController(title: searchLabel, message: nil, preferredStyle: .alert)
        alert.addTextField { field in
            field.text = initial
            field.placeholder = hint
            field.returnKeyType = saving ? .done : .search
            field.clearButtonMode = .whileEditing
            field.autocorrectionType = .no
        }
        let submit = UIAlertAction(title: searchLabel, style: .default) { [weak alert] _ in
            self.query = String((alert?.textFields?.first?.text ?? "").unicodeScalars.prefix(512))
        }
        alert.addAction(submit)
        alert.preferredAction = submit
        alert.addAction(UIAlertAction(title: cancelLabel, style: .cancel) { _ in self.query = "" })
        root.present(alert, animated: true)
    }

    func documentPickerWasCancelled(_ controller: UIDocumentPickerViewController) { picked = "" }

    func documentPicker(_ controller: UIDocumentPickerViewController, didPickDocumentsAt urls: [URL]) {
        guard let source = urls.first, source.isFileURL else { picked = "error"; return }
        let playlist = pickingPlaylist
        DispatchQueue.global(qos: .userInitiated).async {
            // asCopy supplies a temporary copy; never delete the user's original.
            let id = UUID().uuidString.replacingOccurrences(of: "-", with: "")
            let title = String(source.deletingPathExtension().lastPathComponent.unicodeScalars.prefix(200))
            let directory = support.appendingPathComponent("offline", isDirectory: true)
            let destination = directory.appendingPathComponent(id + (playlist ? ".list" : ".m4a"))
            do {
                let size = try source.resourceValues(forKeys: [.fileSizeKey]).fileSize ?? 0
                guard size > 0, size <= (playlist ? 6 : 256) * 1024 * 1024 else { throw CocoaError(.fileReadTooLarge) }
                try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
                try FileManager.default.moveItem(at: source, to: destination)
                DispatchQueue.main.async { self.picked = id + ":" + title }
            } catch {
                DispatchQueue.main.async { self.picked = "error" }
            }
        }
    }

    func command(_ action: String, _ value: String, _ extra: String) -> String? {
        switch action {
        case "languages": return Locale.preferredLanguages.joined(separator: ",")
        case "viewport":
            guard let window = window, let view = window.rootViewController?.view else { return nil }
            let scale = window.screen.scale
            let safe = window.bounds.inset(by: window.safeAreaInsets)
            // winit 0.30 reports the safe size to the Metal renderer but full
            // window coordinates to egui and touch events. Place the drawable
            // at its actual size instead of stretching it across the cutout.
            var origin = CGPoint.zero
            if let layer = view.layer.sublayers?.compactMap({ $0 as? CAMetalLayer }).first,
               abs(layer.drawableSize.width - safe.width * scale) < 1,
               abs(layer.drawableSize.height - safe.height * scale) < 1 {
                let frame = view.convert(safe, from: window)
                if layer.frame != frame {
                    CATransaction.begin()
                    CATransaction.setDisableActions(true)
                    layer.frame = frame
                    CATransaction.commit()
                }
                origin = safe.origin
            }
            return [safe.minX, safe.minY, safe.width, safe.height, origin.x, origin.y]
                .map { String(Int(($0 * scale).rounded())) }.joined(separator: ":")
        case "labels":
            searchLabel = value
            cancelLabel = extra
        case "search", "name": prompt(value, extra, saving: action == "name")
        case "query":
            defer { query = nil }
            return query
        case "pick":
            guard let root = window?.rootViewController, root.presentedViewController == nil else {
                picked = "error"
                return nil
            }
            picked = nil
            pickingPlaylist = value == "playlist"
            let types: [UTType] = pickingPlaylist ? [.commaSeparatedText, .json] : [.mpeg4Audio]
            let picker = UIDocumentPickerViewController(forOpeningContentTypes: types, asCopy: true)
            picker.delegate = self
            root.present(picker, animated: true)
        case "picked":
            defer { picked = nil }
            return picked
        case "advertise":
            service?.stop()
            service = nil
            guard let port = Int32(value), port > 0 else { return nil }
            guard UIApplication.shared.applicationState != .background else { background(); return nil }
            service = NetService(domain: "local.", type: "_groova-link._tcp.", name: "Groova", port: port)
            service?.publish()
        case "youtubeLabels":
            closeLabel = value
            retryLabel = extra
        case "youtube":
            guard UIApplication.shared.applicationState == .active,
                  let root = window?.rootViewController, root.presentedViewController == nil,
                  let player = YouTubePlayer(videoID: value, closeLabel: closeLabel, retryLabel: retryLabel) else { return nil }
            let controller = UINavigationController(rootViewController: player)
            controller.modalPresentationStyle = .fullScreen
            root.present(controller, animated: false)
        case "open":
            if value.range(of: "^[a-zA-Z0-9_-]{11}$", options: .regularExpression) != nil,
               let url = URL(string: "https://music.youtube.com/watch?v=" + value) {
                UIApplication.shared.open(url)
            }
        case "background": break
        default: return playback.command(action, value, extra)
        }
        return nil
    }
}

@_cdecl("groova_command")
public func groovaCommand(_ action: UnsafePointer<CChar>, _ value: UnsafePointer<CChar>,
                          _ extra: UnsafePointer<CChar>, _ out: UnsafeMutablePointer<UInt8>,
                          _ capacity: Int32) -> Int32 {
    let perform = {
        let name = String(cString: action)
        if name == "pairing" { return Pairing.command(String(cString: value), String(cString: extra)) }
        return Host.shared.command(name, String(cString: value), String(cString: extra))
    }
    guard let result = Thread.isMainThread ? perform() : DispatchQueue.main.sync(execute: perform) else { return 0 }
    let bytes = Array(result.utf8)
    guard bytes.count <= Int(capacity) else { return -1 }
    for (index, byte) in bytes.enumerated() { out[index] = byte }
    return Int32(bytes.count + 1)
}

// No @main AppDelegate: eframe/winit drives the one and only UIApplicationMain.
let support = try FileManager.default.url(for: .applicationSupportDirectory, in: .userDomainMask,
                                         appropriateFor: nil, create: true)
exit(support.path.withCString { groova_run($0) })
