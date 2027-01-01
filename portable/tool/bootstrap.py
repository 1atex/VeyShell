"""Generate just one VeyShell native runner. Requires Flutter and Pillow.

Run before flutter pub get in a clean checkout. Existing native projects are
never replaced, to avoid clobbering developers' local provisioning settings.
"""

import argparse
import json
from pathlib import Path
import plistlib
import shutil
import subprocess
import tempfile
from xml.etree import ElementTree

from PIL import Image

ROOT = Path(__file__).resolve().parents[1]
APP_ID = "tech.veyshell.client"
BRAND = "VeyShell"


def replace(path, needle, replacement, expected=1):
    text = path.read_text(encoding="utf-8")
    if text.count(needle) != expected:
        raise RuntimeError(f"Unexpected Flutter template {path.name}: {needle!r}")
    path.write_text(text.replace(needle, replacement), encoding="utf-8")


def icon(path, pixels, *, opaque=False):
    with Image.open(ROOT.parent / "app" / "veyra.ico") as image:
        scaled = image.convert("RGBA").resize((pixels, pixels), Image.Resampling.LANCZOS)
        if opaque:
            # App Store icons may not contain an alpha channel.
            background = Image.new("RGB", scaled.size, "#162636")
            background.paste(scaled, mask=scaled.getchannel("A"))
            scaled = background
        scaled.save(path, format="PNG")


def ios(base):
    runner = base / "Runner"
    info = runner / "Info.plist"
    props = plistlib.loads(info.read_bytes())
    props.update(
        CFBundleDisplayName=BRAND,
        CFBundleName=BRAND,
        CFBundleLocalizations=["en", "ru"],
        NSCameraUsageDescription=(
            "Scan a VeyShell QR code from your other device to link its encrypted server vault. "
            "Сканируйте QR-код VeyShell с другого устройства для подключения зашифрованного хранилища."
        ),
        NSLocalNetworkUsageDescription=(
            "Connect to the SSH and SFTP servers you select on your local network. "
            "Для подключения по SSH и SFTP к выбранным вами серверам в локальной сети."
        ),
    )
    info.write_bytes(plistlib.dumps(props, sort_keys=False))
    # No shared group or cloud keychain. ThisDeviceOnly is set in Dart.
    entitlements = {"keychain-access-groups": ["$(AppIdentifierPrefix)$(PRODUCT_BUNDLE_IDENTIFIER)"]}
    (runner / "Runner.entitlements").write_bytes(plistlib.dumps(entitlements))
    project = base / "Runner.xcodeproj" / "project.pbxproj"
    if f"PRODUCT_BUNDLE_IDENTIFIER = {APP_ID};" not in project.read_text(encoding="utf-8"):
        raise RuntimeError("Incorrect iOS identifier")
    replace(project, "INFOPLIST_FILE = Runner/Info.plist;",
            "INFOPLIST_FILE = Runner/Info.plist;\n"
            "\t\t\t\tCODE_SIGN_ENTITLEMENTS = Runner/Runner.entitlements;", 3)

    for name in ("AppIcon.appiconset", "LaunchImage.imageset"):
        folder = runner / "Assets.xcassets" / name
        entries = json.loads((folder / "Contents.json").read_text(encoding="utf-8"))["images"]
        for item in entries:
            size = float(item.get("size", "96x96").split("x")[0])
            pixels = round(size * int(item["scale"].removesuffix("x")))
            icon(folder / item["filename"], pixels, opaque="size" in item)
    launch = runner / "Base.lproj" / "LaunchScreen.storyboard"
    replace(launch, 'red="1" green="1" blue="1"', 'red="0.086" green="0.149" blue="0.212"')
    replace(launch, 'name="LaunchImage" width="168" height="185"',
            'name="LaunchImage" width="96" height="96"')
    ElementTree.parse(launch)

    # Cover terminal content and credentials in the iOS app-switcher preview.
    delegate = runner / "AppDelegate.swift"
    replace(delegate, "    return super.application(",
            """    NotificationCenter.default.addObserver(
      self, selector: #selector(coverSession), name: UIScene.willDeactivateNotification, object: nil)
    NotificationCenter.default.addObserver(
      self, selector: #selector(revealSession), name: UIScene.didActivateNotification, object: nil)
    return super.application(""")
    replace(delegate, "  func didInitializeImplicitFlutterEngine(",
            """  private var privacyCover: UIView?

  @objc private func coverSession(_ notification: Notification) {
    guard privacyCover == nil, let scene = notification.object as? UIWindowScene,
          let window = scene.windows.first(where: { $0.isKeyWindow }) else { return }
    let cover = UIView(frame: window.bounds)
    cover.autoresizingMask = [.flexibleWidth, .flexibleHeight]
    cover.backgroundColor = UIColor(red: 0.086, green: 0.149, blue: 0.212, alpha: 1)
    window.addSubview(cover)
    privacyCover = cover
  }

  @objc private func revealSession(_ notification: Notification) {
    privacyCover?.removeFromSuperview()
    privacyCover = nil
  }

  func didInitializeImplicitFlutterEngine(""")
    replace(delegate, "  private var privacyCover: UIView?",
            "  private var veyModel: VeyModel?\n  private var veyExport: VeyExport?\n  private var privacyCover: UIView?")
    register = "GeneratedPluginRegistrant.register(with: engineBridge.pluginRegistry)"
    replace(delegate, register, register +
            "\n    veyModel = VeyModel(messenger: engineBridge.applicationRegistrar.messenger())"
            "\n    veyExport = VeyExport(messenger: engineBridge.applicationRegistrar.messenger())")
    # Compile native sources in the template's existing target. No pbxproj UUIDs.
    with delegate.open("a", encoding="utf-8") as output:
        for source in ("Bridge", "Home", "Sync", "Scanner", "Export"):
            code = (ROOT / "apple" / (source + ".swift")).read_text(encoding="utf-8")
            output.write(f'\n#sourceLocation(file: "{source}.swift", line: 1)\n{code}\n#sourceLocation()\n')


def android(base):
    app = base / "app"
    main = app / "src" / "main"
    manifest = main / "AndroidManifest.xml"
    replace(manifest, "    <application\n", """    <uses-permission android:name="android.permission.INTERNET" />
    <application
        android:allowBackup="false"
        android:fullBackupContent="false"
        android:dataExtractionRules="@xml/data_extraction_rules"
        android:usesCleartextTraffic="false"
""")
    replace(manifest, 'android:label="client"', f'android:label="{BRAND}"')
    ElementTree.parse(manifest)
    rules = main / "res" / "xml" / "data_extraction_rules.xml"
    rules.parent.mkdir(exist_ok=True)
    exclusions = "\n".join(f'        <exclude domain="{domain}" path="." />' for domain in
                           ("root", "file", "database", "sharedpref", "external",
                            "device_root", "device_file", "device_database", "device_sharedpref"))
    rules.write_text(f"""<?xml version="1.0" encoding="utf-8"?>
<data-extraction-rules>
    <cloud-backup>
{exclusions}
    </cloud-backup>
    <device-transfer>
{exclusions}
    </device-transfer>
</data-extraction-rules>
""", encoding="utf-8")
    ElementTree.parse(rules)
    activity = main / "kotlin" / Path(*APP_ID.split(".")) / "MainActivity.kt"
    template = ROOT / "tool" / "MainActivity.kt"
    if not activity.is_file() or not template.read_text(encoding="utf-8").startswith(f"package {APP_ID}\n"):
        raise RuntimeError("Incorrect Android activity")
    shutil.copyfile(template, activity)
    gradle = app / "build.gradle.kts"
    replace(gradle, "minSdk = flutter.minSdkVersion", "minSdk = maxOf(23, flutter.minSdkVersion)")
    # Play services downloads the scanner only when the user requests it.
    with gradle.open("a", encoding="utf-8") as output:
        output.write("""
dependencies {
    implementation("com.google.android.gms:play-services-code-scanner:16.1.0")
}
""")
    script = gradle.read_text(encoding="utf-8")
    if f'applicationId = "{APP_ID}"' not in script:
        raise RuntimeError("Incorrect Android identifier")
    # Preview builds use the isolated CI runner's disposable debug certificate.
    if 'signingConfig = signingConfigs.getByName("debug")' not in script:
        raise RuntimeError("Review Android preview signing configuration")
    for density, pixels in (("mdpi", 48), ("hdpi", 72), ("xhdpi", 96),
                            ("xxhdpi", 144), ("xxxhdpi", 192)):
        icon(main / "res" / f"mipmap-{density}" / "ic_launcher.png", pixels)
    for folder in ("drawable", "drawable-v21"):
        path = main / "res" / folder / "launch_background.xml"
        path.write_text("""<?xml version="1.0" encoding="utf-8"?>
<layer-list xmlns:android="http://schemas.android.com/apk/res/android">
    <item><shape android:shape="rectangle"><solid android:color="#162636" /></shape></item>
    <item><bitmap android:gravity="center" android:src="@mipmap/ic_launcher" /></item>
</layer-list>
""", encoding="utf-8")


def linux(base):
    cmake = base / "CMakeLists.txt"
    replace(cmake, 'set(APPLICATION_ID "tech.veyshell.veyshell")',
            f'set(APPLICATION_ID "{APP_ID}")')
    if 'set(BINARY_NAME "veyshell")' not in cmake.read_text(encoding="utf-8"):
        raise RuntimeError("Incorrect Linux binary name")
    with cmake.open("a", encoding="utf-8") as out:
        out.write("""
install(FILES "${CMAKE_CURRENT_SOURCE_DIR}/runner/veyshell.png"
  DESTINATION "${INSTALL_BUNDLE_DATA_DIR}" COMPONENT Runtime)
""")
    icon(base / "runner" / "veyshell.png", 256)
    # Flutter's bundled unwinder can intercept libsecret plugin exceptions
    # before the C++ catch handler. Load the system unwinder first.
    link = 'target_link_libraries(${BINARY_NAME} PRIVATE flutter)'
    replace(base / "runner" / "CMakeLists.txt", link,
            'target_link_libraries(${BINARY_NAME} PRIVATE "-Wl,--no-as-needed" gcc_s "-Wl,--as-needed")\n' + link)
    runner = base / "runner" / "my_application.cc"
    replace(runner, 'gtk_window_set_title(window, "veyshell");', """
  gtk_window_set_title(window, "VeyShell");
  g_autofree gchar* executable = g_file_read_link("/proc/self/exe", nullptr);
  if (executable != nullptr) {
    g_autofree gchar* folder = g_path_get_dirname(executable);
    g_autofree gchar* icon = g_build_filename(folder, "data", "veyshell.png", nullptr);
    gtk_window_set_icon_from_file(window, icon, nullptr);
  }""")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    handlers = {"ios": ios, "android": android, "linux": linux}
    parser.add_argument("platform", choices=handlers)
    target = parser.parse_args().platform
    flutter = shutil.which("flutter")
    if flutter is None:
        parser.error("Add Flutter to PATH first.")
    output = ROOT / target
    if output.exists() or output.is_symlink():
        parser.error(f"{output} already exists. Reuse it or build from a clean checkout.")
    with tempfile.TemporaryDirectory(prefix="veyshell_") as folder:
        project = "veyshell" if target == "linux" else "client"
        subprocess.run(
            [flutter, "create", "--no-pub", f"--platforms={target}",
             "--org=tech.veyshell", f"--project-name={project}", project],
            check=True, cwd=folder,
        )
        generated = Path(folder) / project / target
        handlers[target](generated)
        shutil.copytree(generated, output)
    print(f"Generated {output} ({APP_ID})")


if __name__ == "__main__":
    main()
