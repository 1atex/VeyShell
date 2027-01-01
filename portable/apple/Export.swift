import Flutter
import UIKit

/// Export only a completed download from the private transfer cache. UIKit
/// performs the local copy, keeping the file itself out of the platform channel.
@MainActor
final class VeyExport: NSObject, UIDocumentPickerDelegate, UIAdaptivePresentationControllerDelegate {
    private let channel: FlutterMethodChannel
    private var completion: FlutterResult?
    private weak var picker: UIDocumentPickerViewController?

    init(messenger: FlutterBinaryMessenger) {
        channel = FlutterMethodChannel(name: "tech.veyshell.client/export", binaryMessenger: messenger)
        super.init()
        channel.setMethodCallHandler { [weak self] call, reply in
            guard let self, call.method == "export", let path = call.arguments as? String else {
                reply(FlutterMethodNotImplemented)
                return
            }
            self.present(path, reply)
        }
    }

    private func present(_ path: String, _ reply: @escaping FlutterResult) {
        let source = URL(fileURLWithPath: path).standardizedFileURL.resolvingSymlinksInPath()
        let folder = source.deletingLastPathComponent()
        let base = folder.deletingLastPathComponent()
        let caches = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask)
        let roots = (caches + [FileManager.default.temporaryDirectory]).map {
            $0.appendingPathComponent("veyshell-xfer-v1").standardizedFileURL.resolvingSymlinksInPath().path
        }
        let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
        guard completion == nil, roots.contains(base.path), folder.lastPathComponent.hasPrefix("part-"),
              (try? source.resourceValues(forKeys: [.isRegularFileKey]))?.isRegularFile == true,
              let root = scenes.filter({ $0.activationState == .foregroundActive })
                .flatMap({ $0.windows }).first(where: { $0.isKeyWindow })?.rootViewController,
              root.presentedViewController == nil else {
            reply(FlutterError(code: "export", message: nil, details: nil))
            return
        }
        let dialog = UIDocumentPickerViewController(forExporting: [source], asCopy: true)
        dialog.delegate = self
        dialog.presentationController?.delegate = self
        completion = reply
        picker = dialog
        root.present(dialog, animated: true)
    }

    private func finish(_ controller: UIViewController, saved: Bool) {
        guard controller === picker else { return }
        let reply = completion
        completion = nil
        picker = nil
        reply?(saved)
    }

    func documentPicker(_ controller: UIDocumentPickerViewController, didPickDocumentsAt urls: [URL]) {
        finish(controller, saved: !urls.isEmpty)
    }

    func documentPickerWasCancelled(_ controller: UIDocumentPickerViewController) {
        finish(controller, saved: false)
    }

    func presentationControllerDidDismiss(_ presentationController: UIPresentationController) {
        finish(presentationController.presentedViewController, saved: false)
    }
}
