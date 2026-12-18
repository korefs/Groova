import UIKit
import WebKit

// A foreground-only player. The web session is separate from the catalog and
// AVPlayer. No JavaScript bridge, saved sign-in or automatic playback.
final class YouTubePlayer: UIViewController, WKNavigationDelegate {
    private let embed: URL
    private let referrer: String
    private var web: WKWebView?
    private var loading: WKNavigation?
    private let retry = UIButton(type: .system)

    init?(videoID: String, closeLabel: String, retryLabel: String) {
        guard videoID.utf8.count == 11, videoID.range(of: "^[a-zA-Z0-9_-]{11}$", options: .regularExpression) != nil,
              let url = URL(string: "https://www.youtube.com/embed/" + videoID + "?playsinline=1&fs=0"),
              let bundle = Bundle.main.bundleIdentifier else { return nil }
        embed = url
        referrer = "https://" + bundle.lowercased()
        super.init(nibName: nil, bundle: nil)
        title = "YouTube"
        retry.setTitle(retryLabel, for: .normal)
        retry.titleLabel?.numberOfLines = 0
        retry.titleLabel?.textAlignment = .center
        retry.addTarget(self, action: #selector(loadPlayer), for: .touchUpInside)
        retry.isHidden = true
        navigationItem.leftBarButtonItem = UIBarButtonItem(title: closeLabel, style: .done,
                                                           target: self, action: #selector(close))
        NotificationCenter.default.addObserver(self, selector: #selector(background(_:)),
            name: UIApplication.didEnterBackgroundNotification, object: nil)
    }

    required init?(coder: NSCoder) { return nil }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .black
        let config = WKWebViewConfiguration()
        config.websiteDataStore = .nonPersistent()
        config.allowsInlineMediaPlayback = true
        config.allowsPictureInPictureMediaPlayback = false
        config.mediaTypesRequiringUserActionForPlayback = .all
        let web = WKWebView(frame: .zero, configuration: config)
        self.web = web
        web.navigationDelegate = self
        view.addSubview(web)
        view.addSubview(retry)
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        guard let web else { return }
        let frame = view.safeAreaLayoutGuide.layoutFrame
        guard frame.width >= 200, frame.height >= 200 else { close(); return }
        let initial = web.frame.isEmpty
        web.frame = frame
        retry.frame = frame.insetBy(dx: 20, dy: 20)
        if initial { loadPlayer() }
    }

    @objc private func loadPlayer() {
        guard let web else { return }
        retry.isHidden = true
        web.isHidden = false
        var request = URLRequest(url: embed)
        request.setValue(referrer, forHTTPHeaderField: "Referer")
        loading = web.load(request)
    }

    // Only replace a failed page load, never a video restriction or an ad.
    private func loadFailed(_ navigation: WKNavigation?) {
        guard let navigation, navigation === loading else { return }
        web?.isHidden = true
        retry.isHidden = false
    }

    func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
        loadFailed(navigation)
    }

    func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
        loadFailed(navigation)
    }

    func webView(_ webView: WKWebView, decidePolicyFor action: WKNavigationAction,
                 decisionHandler: @escaping @MainActor @Sendable (WKNavigationActionPolicy) -> Void) {
        if action.targetFrame?.isMainFrame == false || action.request.url == embed {
            decisionHandler(.allow)
            return
        }
        decisionHandler(.cancel)
        if action.navigationType == .linkActivated, let url = action.request.url, url.scheme == "https" {
            UIApplication.shared.open(url)
        }
    }

    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) { close() }

    @objc private func background(_ notification: Notification) { close() }

    @objc private func close() {
        guard let web else { return }
        web.pauseAllMediaPlayback(completionHandler: nil)
        web.stopLoading()
        web.removeFromSuperview()
        self.web = nil
        dismiss(animated: UIApplication.shared.applicationState == .active)
    }
}
