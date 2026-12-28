import SwiftUI
import AVFoundation
import UIKit

private enum VeyScanEvent {
    case key(String), invalid, unavailable
}

// No URL handlers, clipboard or file imports. Only a QR seen in this camera
// session can produce a pairing request. Do not normalize/percent-decode text.
private func veyScannedKey(_ text: String) -> String? {
    let prefix = "veyshell:link:"
    guard text.utf8.starts(with: prefix.utf8), text.utf8.count <= prefix.utf8.count + 242 else { return nil }
    let code = String(text.dropFirst(prefix.count))
    return !code.hasPrefix("vs2.") && !code.hasPrefix("vsh2.") && veyKeyShape(code) ? code : nil
}

// Fast input filter. Dart validates the full authority and key before use.
private func veyKeyShape(_ code: String) -> Bool {
    code.utf8.count <= 242 && code.range(
        of: #"\A(?:(?:vs1|vsh1\.[a-z0-9.-]{1,120}(?::[0-9]{1,5})?)|(?:vs2|vsh2\.[a-z0-9.-]{1,120}(?::[0-9]{1,5})?)\.[A-Za-z0-9_-]{43}|(?:vd2|vdh2\.[a-z0-9.-]{1,120}(?::[0-9]{1,5})?)\.[A-Za-z0-9_-]{43}\.[A-Za-z0-9_-]{22})\.[A-Za-z0-9_-]{43}\z"#,
        options: .regularExpression) != nil
}

private final class VeyCameraLayer: UIView {
    override class var layerClass: AnyClass { AVCaptureVideoPreviewLayer.self }
    var preview: AVCaptureVideoPreviewLayer { layer as! AVCaptureVideoPreviewLayer }

    override func layoutSubviews() {
        super.layoutSubviews()
        guard let orientation = window?.windowScene?.interfaceOrientation,
              let connection = preview.connection, connection.isVideoOrientationSupported else { return }
        switch orientation {
        case .landscapeLeft: connection.videoOrientation = .landscapeLeft
        case .landscapeRight: connection.videoOrientation = .landscapeRight
        case .portraitUpsideDown: connection.videoOrientation = .portraitUpsideDown
        default: connection.videoOrientation = .portrait
        }
    }
}

// AVCaptureSession configuration, callbacks and shutdown share a serial queue.
// Only the preview, delivery gate and SwiftUI state are touched on the main actor.
private final class VeyCameraDriver: NSObject, AVCaptureMetadataOutputObjectsDelegate {
    private let queue = DispatchQueue(label: "tech.veyshell.pairing.camera")
    private let session = AVCaptureSession()
    private let metadata = AVCaptureMetadataOutput()
    private var finished = false
    private var warned = false
    @MainActor private var visible = true
    private let deliver: @MainActor (VeyScanEvent) -> Void

    init(deliver: @escaping @MainActor (VeyScanEvent) -> Void) {
        self.deliver = deliver
        super.init()
    }

    @MainActor
    func start(on view: VeyCameraLayer) {
        view.preview.videoGravity = .resizeAspectFill
        view.preview.session = session
        queue.async { [self] in
            guard let camera = AVCaptureDevice.default(for: .video),
                  let input = try? AVCaptureDeviceInput(device: camera),
                  session.canAddInput(input) else { finish(.unavailable); return }
            session.addInput(input)
            guard session.canAddOutput(metadata) else { finish(.unavailable); return }
            session.addOutput(metadata)
            guard metadata.availableMetadataObjectTypes.contains(.qr) else {
                finish(.unavailable)
                return
            }
            metadata.setMetadataObjectsDelegate(self, queue: queue)
            metadata.metadataObjectTypes = [.qr]
            session.startRunning()
            if !session.isRunning { finish(.unavailable) }
        }
    }

    @MainActor
    func cancel() {
        visible = false
        queue.async { [self] in finish(nil) }
    }

    private func finish(_ event: VeyScanEvent?) {
        guard !finished else { return }
        finished = true
        metadata.setMetadataObjectsDelegate(nil, queue: nil)
        if session.isRunning { session.stopRunning() }
        if let event { emit(event) }
    }

    private func emit(_ event: VeyScanEvent) {
        DispatchQueue.main.async { [self] in
            if visible { deliver(event) }
        }
    }

    func metadataOutput(_ output: AVCaptureMetadataOutput,
                        didOutput objects: [AVMetadataObject], from connection: AVCaptureConnection) {
        guard !finished, !objects.isEmpty else { return }
        if objects.count == 1, let qr = objects.first as? AVMetadataMachineReadableCodeObject,
           qr.type == .qr, let text = qr.stringValue, let key = veyScannedKey(text) {
            finish(.key(key))
        } else if !warned {
            warned = true
            emit(.invalid)
        }
    }
}

private struct VeyCamera: UIViewRepresentable {
    let deliver: @MainActor (VeyScanEvent) -> Void

    func makeCoordinator() -> VeyCameraDriver { VeyCameraDriver(deliver: deliver) }

    func makeUIView(context: Context) -> VeyCameraLayer {
        let view = VeyCameraLayer()
        context.coordinator.start(on: view)
        return view
    }

    func updateUIView(_ uiView: VeyCameraLayer, context: Context) {}

    static func dismantleUIView(_ uiView: VeyCameraLayer, coordinator: VeyCameraDriver) {
        coordinator.cancel()
    }
}

@MainActor
struct VeyScanner: View {
    @ObservedObject var model: VeyModel
    let join: (String) -> Void
    let close: () -> Void
    @State private var permission = AVCaptureDevice.authorizationStatus(for: .video)
    @State private var active = true
    @State private var invalid = false
    @State private var failed = false
    @State private var finished = false

    private var palette: VeyHomePalette { VeyHomePalette(dark: model.dark, id: model.palette) }
    private func tr(_ en: String, _ ru: String) -> String { model.tr(en, ru) }

    var body: some View {
        NavigationView {
            ScrollView {
                VStack(spacing: 22) {
                    if permission == .authorized && !failed {
                        finder
                        Text(invalid
                            ? tr("Show one VeyShell pairing code. Other QR codes are ignored.",
                                 "Покажите один код подключения VeyShell. Другие QR-коды игнорируются.")
                            : tr("On your other device open Sync and show its recovery QR code.",
                                 "На другом устройстве откройте синхронизацию и покажите QR-код восстановления."))
                            .font(.headline)
                        Text(tr("Scanning links this device immediately. Use only a code from your own vault.",
                                "После сканирования устройство подключится сразу. Используйте код только из своего хранилища."))
                            .foregroundColor(.secondary)
                    } else if permission == .notDetermined {
                        ProgressView()
                    } else {
                        Image(systemName: "camera.fill").font(.largeTitle).foregroundColor(palette.accent)
                        Text(tr("Camera unavailable", "Камера недоступна")).font(.headline)
                        Text(tr("Allow camera access in Settings or enter the recovery key manually.",
                                "Разрешите доступ к камере в настройках или введите ключ вручную."))
                            .foregroundColor(.secondary)
                        if permission == .denied {
                            Button(tr("Open Settings", "Открыть настройки")) {
                                if let settings = URL(string: UIApplication.openSettingsURLString) {
                                    UIApplication.shared.open(settings)
                                }
                            }.buttonStyle(.bordered)
                        }
                    }
                }
                .multilineTextAlignment(.center).frame(maxWidth: 430).padding(24)
                .frame(maxWidth: .infinity)
            }
            .background(palette.base.ignoresSafeArea())
            .navigationTitle(tr("Scan QR code", "Сканировать QR-код"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button(tr("Cancel", "Отмена")) { finished = true; close() }
                }
            }
        }
        .navigationViewStyle(.stack)
        .tint(palette.accent)
        .onAppear {
            if permission == .notDetermined {
                AVCaptureDevice.requestAccess(for: .video) { _ in
                    DispatchQueue.main.async { permission = AVCaptureDevice.authorizationStatus(for: .video) }
                }
            }
        }
        .onReceive(NotificationCenter.default.publisher(for: UIApplication.willResignActiveNotification)) { _ in
            active = false
        }
        .onReceive(NotificationCenter.default.publisher(for: UIApplication.didBecomeActiveNotification)) { _ in
            permission = AVCaptureDevice.authorizationStatus(for: .video)
            active = true
        }
        .onDisappear { finished = true }
    }

    private var finder: some View {
        ZStack {
            Color.black
            if active && !finished {
                VeyCamera { event in
                    guard !finished, active, UIApplication.shared.applicationState == .active else { return }
                    switch event {
                    case .invalid: invalid = true
                    case .unavailable: failed = true
                    case .key(let key):
                        finished = true
                        join(key)
                    }
                }
            }
            RoundedRectangle(cornerRadius: 18, style: .continuous)
                .stroke(Color.white.opacity(0.9), lineWidth: 2)
                .padding(28)
        }
        .aspectRatio(1, contentMode: .fit)
        .clipShape(RoundedRectangle(cornerRadius: 28, style: .continuous))
        .accessibilityHidden(true).privacySensitive()
    }
}
