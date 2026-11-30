import Cocoa
import Quartz
import UniformTypeIdentifiers
import WebKit

/// Quick Look preview for Parquet, JSON, YAML, Markdown, Mermaid, Jupyter notebooks and source code.
///
/// The Rust core renders the file to an HTML page; it is shown in a WKWebView
/// so the page's controls work (expand/collapse all, tree/text toggle, copy,
/// Mermaid rendering).
final class PreviewViewController: NSViewController, QLPreviewingController, WKNavigationDelegate, WKScriptMessageHandler, WKScriptMessageHandlerWithReply {

    private var webView: WKWebView!
    private var pendingHandler: ((Error?) -> Void)?
    private var mermaidInjected = false
    /// The file being shown, for the table pages' paging requests.
    private var currentPath: String?

    /// Bundled mermaid.js, loaded once per extension process.
    private static let mermaidScript: WKUserScript? = {
        guard let url = Bundle(for: PreviewViewController.self).url(forResource: "mermaid.min", withExtension: "js"),
              let source = try? String(contentsOf: url, encoding: .utf8) else { return nil }
        return WKUserScript(source: source, injectionTime: .atDocumentStart, forMainFrameOnly: true)
    }()

    override var nibName: NSNib.Name? { nil }

    override func loadView() {
        let contentController = WKUserContentController()
        contentController.add(WeakScriptHandler(self), name: "copy")
        contentController.add(WeakScriptHandler(self), name: "settings")
        contentController.addScriptMessageHandler(WeakReplyHandler(self), contentWorld: .page, name: "rows")

        let config = WKWebViewConfiguration()
        config.userContentController = contentController

        webView = WKWebView(frame: NSRect(x: 0, y: 0, width: 960, height: 680), configuration: config)
        webView.autoresizingMask = [.width, .height]
        webView.navigationDelegate = self
        webView.setValue(false, forKey: "drawsBackground") // no white flash in dark mode
        view = webView
        preferredContentSize = NSSize(width: 960, height: 680)
    }

    func preparePreviewOfFile(at url: URL, completionHandler handler: @escaping (Error?) -> Void) {
        let path = url.path
        currentPath = path
        // Only inject the (large) Mermaid library for documents that may contain diagrams.
        let ext = url.pathExtension.lowercased()
        let mayHaveDiagrams = ["md", "markdown", "mdown", "mkd", "mkdn", "mmd", "mermaid", "ipynb"].contains(ext)
        // Documents (Markdown, notebooks, source code) read top to bottom: open them
        // in a tall window. The page centres them in a column of limited width.
        let settings = PreviewSettings.load()
        let isDocument = Self.isDocument(url)
        let screen = view.window?.screen ?? NSScreen.main
        preferredContentSize = isDocument
            ? Self.documentSize(width: settings.documentWidth, screen: screen)
            : NSSize(width: 960 * settings.textScale, height: 680 * settings.textScale)
        webView.pageZoom = settings.textScale

        DispatchQueue.global(qos: .userInitiated).async {
            var html: String
            if let cString = fp_render_html(path) {
                html = String(cString: cString)
                fp_free_string(cString)
            } else {
                html = "<p>Preview failed.</p>"
            }
            if isDocument {
                // The centred column is as wide as the window (in CSS pixels, after zoom),
                // and stays that wide when the window is made bigger.
                let column = Int(settings.documentWidth / settings.textScale)
                html = html.replacingOccurrences(
                    of: "</head>",
                    with: "<style>body.doc{max-width:\(column)px}</style></head>",
                    options: [], range: html.range(of: "</head>"))
            }
            DispatchQueue.main.async {
                if mayHaveDiagrams, !self.mermaidInjected, let script = Self.mermaidScript {
                    self.webView.configuration.userContentController.addUserScript(script)
                    self.mermaidInjected = true
                }
                self.pendingHandler = handler
                self.webView.loadHTMLString(html, baseURL: nil)
            }
        }
    }

    private static let documentExtensions: Set<String> = ["md", "markdown", "mdown", "mkd", "mkdn", "ipynb"]

    private static func isDocument(_ url: URL) -> Bool {
        let ext = url.pathExtension.lowercased()
        if documentExtensions.contains(ext) { return true }
        let type = (try? url.resourceValues(forKeys: [.contentTypeKey]))?.contentType
            ?? UTType(filenameExtension: ext)
        return type?.conforms(to: .sourceCode) ?? false
    }

    /// Nearly the full height of the screen; the width the settings ask for.
    private static func documentSize(width: CGFloat, screen: NSScreen?) -> NSSize {
        guard let visible = screen?.visibleFrame.size else {
            return NSSize(width: width, height: 900)
        }
        return NSSize(width: min(width, (visible.width * 0.95).rounded()),
                      height: max(680, (visible.height * 0.9).rounded()))
    }

    // MARK: WKNavigationDelegate

    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        finish(nil)
    }

    func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
        finish(error)
    }

    func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
        finish(error)
    }

    /// Links in Markdown open in the default browser instead of inside the preview.
    func webView(_ webView: WKWebView, decidePolicyFor action: WKNavigationAction,
                 decisionHandler: @escaping (WKNavigationActionPolicy) -> Void) {
        if action.navigationType == .linkActivated, let url = action.request.url {
            if url.scheme == "about" { // in-page anchors
                decisionHandler(.allow)
                return
            }
            NSWorkspace.shared.open(url)
            decisionHandler(.cancel)
            return
        }
        decisionHandler(.allow)
    }

    private func finish(_ error: Error?) {
        pendingHandler?(error)
        pendingHandler = nil
    }

    // MARK: WKScriptMessageHandler

    /// The page's Copy button posts the text here; the gear button posts "settings".
    func userContentController(_ userContentController: WKUserContentController, didReceive message: WKScriptMessage) {
        switch message.name {
        case "copy":
            guard let text = message.body as? String else { return }
            let pasteboard = NSPasteboard.general
            pasteboard.clearContents()
            pasteboard.setString(text, forType: .string)
        case "settings":
            Self.openHostApp()
        default:
            break
        }
    }

    /// Opens the app that carries this extension (…/PeekAtYou.app/Contents/PlugIns/X.appex),
    /// whose window holds the preview settings.
    private static func openHostApp() {
        let app = Bundle.main.bundleURL
            .deletingLastPathComponent() // PlugIns
            .deletingLastPathComponent() // Contents
            .deletingLastPathComponent() // PeekAtYou.app
        guard app.pathExtension == "app" else { return }
        NSWorkspace.shared.open(app)
    }
}

extension PreviewViewController {
    /// Table pages (TSV, JSON Lines, SQLite) ask for more rows here; the Rust
    /// core reads just that part of the file.
    func userContentController(_ userContentController: WKUserContentController, didReceive message: WKScriptMessage,
                               replyHandler: @escaping (Any?, String?) -> Void) {
        guard message.name == "rows", let request = message.body as? String, let path = currentPath else {
            replyHandler(nil, "no file")
            return
        }
        DispatchQueue.global(qos: .userInitiated).async {
            var reply = "{\"error\":\"failed\"}"
            if let cString = fp_rows(path, request) {
                reply = String(cString: cString)
                fp_free_string(cString)
            }
            DispatchQueue.main.async { replyHandler(reply, nil) }
        }
    }
}

/// Avoids the retain cycle for reply handlers too.
private final class WeakReplyHandler: NSObject, WKScriptMessageHandlerWithReply {
    weak var target: WKScriptMessageHandlerWithReply?
    init(_ target: WKScriptMessageHandlerWithReply) { self.target = target }
    func userContentController(_ controller: WKUserContentController, didReceive message: WKScriptMessage,
                               replyHandler: @escaping (Any?, String?) -> Void) {
        guard let target else { replyHandler(nil, "gone"); return }
        target.userContentController(controller, didReceive: message, replyHandler: replyHandler)
    }
}

/// Settings chosen in the host app (Small / Medium / Large / XL presets),
/// read from the shared preferences domain on every preview.
struct PreviewSettings {
    var documentWidth: CGFloat
    var textScale: CGFloat

    static let suite = "local.peekatyou.shared"
    static let widths: [String: CGFloat] = ["small": 900, "medium": 1000, "large": 1200, "xl": 1440]
    static let textScales: [String: CGFloat] = ["small": 0.9, "medium": 1.0, "large": 1.15, "xl": 1.3]
    static let defaultPreset = "large"

    static func load() -> PreviewSettings {
        let defaults = UserDefaults(suiteName: suite)
        func preset(_ key: String) -> String { defaults?.string(forKey: key) ?? defaultPreset }
        return PreviewSettings(
            documentWidth: widths[preset("documentWindowWidth")] ?? widths[defaultPreset]!,
            textScale: textScales[preset("textSize")] ?? textScales[defaultPreset]!)
    }
}

/// Avoids the retain cycle WKUserContentController creates with its handlers.
private final class WeakScriptHandler: NSObject, WKScriptMessageHandler {
    weak var target: WKScriptMessageHandler?
    init(_ target: WKScriptMessageHandler) { self.target = target }
    func userContentController(_ controller: WKUserContentController, didReceive message: WKScriptMessage) {
        target?.userContentController(controller, didReceive: message)
    }
}
