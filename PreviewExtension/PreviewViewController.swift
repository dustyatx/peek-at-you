import Cocoa
import Quartz
import WebKit

/// Quick Look preview for Parquet, JSON, YAML, Markdown, Mermaid, Jupyter notebooks and source code.
///
/// The Rust core renders the file to an HTML page; it is shown in a WKWebView
/// so the page's controls work (expand/collapse all, tree/text toggle, copy,
/// Mermaid rendering).
final class PreviewViewController: NSViewController, QLPreviewingController, WKNavigationDelegate, WKScriptMessageHandler {

    private var webView: WKWebView!
    private var pendingHandler: ((Error?) -> Void)?
    private var mermaidInjected = false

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
        // Only inject the (large) Mermaid library for documents that may contain diagrams.
        let ext = url.pathExtension.lowercased()
        let mayHaveDiagrams = ["md", "markdown", "mdown", "mkd", "mkdn", "mmd", "mermaid", "ipynb"].contains(ext)

        DispatchQueue.global(qos: .userInitiated).async {
            let html: String
            if let cString = fp_render_html(path) {
                html = String(cString: cString)
                fp_free_string(cString)
            } else {
                html = "<p>Preview failed.</p>"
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

    /// The page's Copy button posts the text here.
    func userContentController(_ userContentController: WKUserContentController, didReceive message: WKScriptMessage) {
        guard message.name == "copy", let text = message.body as? String else { return }
        let pasteboard = NSPasteboard.general
        pasteboard.clearContents()
        pasteboard.setString(text, forType: .string)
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
