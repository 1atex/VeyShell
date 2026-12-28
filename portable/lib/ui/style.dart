import 'package:flutter/material.dart';

import '../models.dart';
import '../ssh.dart';

typedef DisplayOptions = ({
  bool compact,
  int terminalFont,
  String terminalPalette,
});

class DisplayScope extends InheritedWidget {
  const DisplayScope({required this.options, required super.child, super.key});
  final DisplayOptions options;
  @override
  bool updateShouldNotify(DisplayScope oldWidget) =>
      oldWidget.options != options;
}

extension Labels on BuildContext {
  DisplayOptions get display =>
      dependOnInheritedWidgetOfExactType<DisplayScope>()?.options ??
      (compact: false, terminalFont: 14, terminalPalette: 'match');
  bool get ru => Localizations.localeOf(this).languageCode == 'ru';
  String tr(String en, String russian) => ru ? russian : en;
  ColorScheme get colors => Theme.of(this).colorScheme;

  String error(Object e) {
    if (e is SshFailure) return e.message(ru);
    final code = e is LibraryError ? e.code : '';
    return switch (code) {
      'missing' => tr(
        'Vault or profile not found.',
        'Хранилище или профиль не найден.',
      ),
      'conflict' => tr(
        'Sync paused to protect your edits or saved logins. Choose which copy to keep.',
        'Синхронизация остановлена, чтобы сохранить правки или данные входа. Выберите нужную версию.',
      ),
      'secretFormat' => tr(
        'Sync requires OpenSSH keys up to 64 KiB and passwords up to 2,560 bytes.',
        'Для синхронизации нужны ключи OpenSSH до 64 КиБ и пароли до 2560 байт.',
      ),
      'secretAlias' => tr(
        'Profiles for the same SSH account have different login details.',
        'У профилей одного аккаунта SSH различаются данные входа.',
      ),
      'secretsRequired' => tr(
        'The vault contains logins. Enable login sync to upload changes.',
        'В хранилище есть данные входа. Для отправки изменений включите их синхронизацию.',
      ),
      'rateLimit' => tr(
        'Vault creation limit reached. Retry the upload in an hour.',
        'Достигнут лимит создания хранилищ. Повторите отправку через час.',
      ),
      'revoked' => tr(
        'Device access unavailable. The key may have been revoked. Your local list is intact.',
        'Доступ отозван или хранилище недоступно. Локальный список сохранён.',
      ),
      'deviceLimit' => tr(
        'All 15 device slots are in use. Revoke a device first.',
        'Заняты все 15 мест. Сначала отзовите доступ у одного устройства.',
      ),
      'ownerOnly' => tr(
        'Open this vault with the owner key to manage devices.',
        'Управлять устройствами можно с ключом владельца.',
      ),
      'deviceLabel' => tr(
        'Choose a unique, short device name (up to 64 UTF-8 bytes).',
        'Дайте устройству короткое уникальное имя (до 64 байт UTF-8).',
      ),
      'deviceServer' => tr(
        'This server needs an update for device access.',
        'Обновите сервер для управления доступом устройств.',
      ),
      'selfHost' => tr(
        'Check the sync server address and setup code.',
        'Проверьте адрес сервера синхронизации и код настройки.',
      ),
      'offline' => tr(
        'Cannot reach the sync server.',
        'Сервер синхронизации недоступен.',
      ),
      'invalid' || 'auth' => tr(
        'Could not verify the key or data.',
        'Не удалось проверить ключ или данные.',
      ),
      'notEmpty' => tr(
        'Joining requires an empty server list.',
        'Для подключения нужен пустой список серверов.',
      ),
      'storage' => tr(
        'Unlock the device keyring and try again.',
        'Разблокируйте системную связку ключей и повторите.',
      ),
      'dirty' => tr(
        'There are unsent changes on this device.',
        'На этом устройстве есть неотправленные изменения.',
      ),
      'staleEditor' => tr(
        'This profile changed while you were editing. Reopen it and try again.',
        'Профиль изменился во время редактирования. Откройте его заново.',
      ),
      'duplicate' => tr(
        'This entry already exists.',
        'Такая запись уже существует.',
      ),
      'tooLarge' => tr(
        'The size limit was reached.',
        'Превышено ограничение по размеру.',
      ),
      'busy' => tr(
        'Another operation is in progress.',
        'Дождитесь окончания операции.',
      ),
      _ => tr(
        'Operation failed. Check access and try again.',
        'Операция не удалась. Проверьте доступ и повторите.',
      ),
    };
  }

  void notify(String text) {
    ScaffoldMessenger.of(this)
      ..hideCurrentSnackBar()
      ..showSnackBar(SnackBar(content: Text(text)));
  }
}

Future<bool> confirm(
  BuildContext context,
  String title,
  String detail,
  String action, {
  bool destructive = false,
}) async {
  return await showDialog<bool>(
        context: context,
        builder: (c) => AlertDialog(
          scrollable: true,
          title: Text(title),
          content: SelectableText(detail),
          actions: [
            TextButton(
              onPressed: () => Navigator.pop(c),
              child: Text(c.tr('Cancel', 'Отмена')),
            ),
            FilledButton(
              style: destructive
                  ? FilledButton.styleFrom(
                      backgroundColor: c.colors.error,
                      foregroundColor: c.colors.onError,
                    )
                  : null,
              onPressed: () => Navigator.pop(c, true),
              child: Text(action),
            ),
          ],
        ),
      ) ??
      false;
}

ThemeData veyTheme(bool dark, [String palette = 'mint']) {
  Color shade(int a, int b) => Color(0xff000000 | (dark ? a : b));
  final (base, card, accent, secondary, onAccent) = switch (palette) {
    'ocean' => (
      shade(0x091525, 0xf0f6ff),
      shade(0x112940, 0xffffff),
      shade(0x79beff, 0x135daf),
      shade(0x54dccb, 0x006f72),
      shade(0x061f3b, 0xffffff),
    ),
    'violet' => (
      shade(0x171325, 0xf7f3ff),
      shade(0x28203d, 0xffffff),
      shade(0xc4a2ff, 0x6741ab),
      shade(0xf39ed4, 0x993768),
      shade(0x241039, 0xffffff),
    ),
    'graphite' => (
      shade(0x101113, 0xf3f4f6),
      shade(0x212327, 0xffffff),
      shade(0xe2e6ef, 0x333a46),
      shade(0xa5ccff, 0x184f86),
      shade(0x15171b, 0xffffff),
    ),
    'rose' => (
      shade(0x21141d, 0xfff3f6),
      shade(0x36212d, 0xffffff),
      shade(0xffaac7, 0x9e315f),
      shade(0xffca98, 0x8e451e),
      shade(0x401324, 0xffffff),
    ),
    'amber' => (
      shade(0x1c1611, 0xfff7ee),
      shade(0x30251d, 0xffffff),
      shade(0xffbd63, 0x985000),
      shade(0xff8f85, 0xab3434),
      shade(0x341d04, 0xffffff),
    ),
    _ => (
      shade(0x0d1320, 0xf2f5fa),
      shade(0x192333, 0xffffff),
      shade(0x69e3c4, 0x007360),
      shade(0x75acff, 0x1d5fc5),
      shade(0x062b26, 0xffffff),
    ),
  };
  final ink = shade(0xd9dfe6, 0x262e35);
  final scheme =
      ColorScheme.fromSeed(
        seedColor: accent,
        brightness: dark ? Brightness.dark : Brightness.light,
      ).copyWith(
        primary: accent,
        onPrimary: onAccent,
        secondary: secondary,
        primaryContainer: Color.lerp(card, accent, dark ? .19 : .13),
        onPrimaryContainer: ink,
        secondaryContainer: Color.lerp(card, secondary, .12),
        onSecondaryContainer: ink,
        surface: base,
        surfaceContainerLow: Color.lerp(base, card, .52),
        surfaceContainer: card,
        surfaceContainerHigh: Color.lerp(card, ink, .07),
        onSurface: ink,
        onSurfaceVariant: shade(0xb2bdca, 0x4b565f),
      );
  return ThemeData(
    colorScheme: scheme,
    useMaterial3: true,
    scaffoldBackgroundColor: scheme.surface,
    appBarTheme: AppBarTheme(
      backgroundColor: scheme.surfaceContainerLow,
      scrolledUnderElevation: 0,
      centerTitle: false,
    ),
    popupMenuTheme: PopupMenuThemeData(
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(20)),
      color: scheme.surfaceContainerHigh,
    ),
    bottomSheetTheme: BottomSheetThemeData(
      backgroundColor: scheme.surfaceContainer,
      showDragHandle: true,
    ),
    navigationBarTheme: NavigationBarThemeData(
      backgroundColor: scheme.surfaceContainerLow,
      indicatorColor: scheme.primaryContainer,
      height: 68,
    ),
    inputDecorationTheme: InputDecorationTheme(
      filled: true,
      fillColor: scheme.surfaceContainerHigh,
      border: OutlineInputBorder(
        borderRadius: BorderRadius.circular(18),
        borderSide: BorderSide.none,
      ),
      focusedBorder: OutlineInputBorder(
        borderRadius: BorderRadius.circular(18),
        borderSide: BorderSide(color: scheme.primary, width: 2),
      ),
    ),
  );
}

// Same three paths as assets/logo.svg, without the launcher background.
class Mark extends CustomPainter {
  const Mark();
  @override
  void paint(Canvas canvas, Size size) {
    canvas.save();
    canvas.scale(size.width / 760, size.height / 600);
    canvas.translate(-100, 750);
    final paint = Paint()..color = const Color(0xff93b8e4);
    canvas.drawPath(
      Path()
        ..moveTo(153, -716)
        ..lineTo(301, -716)
        ..quadraticBezierTo(347, -716, 369, -675)
        ..lineTo(460, -508)
        ..lineTo(364, -335)
        ..lineTo(130, -673)
        ..quadraticBezierTo(104, -716, 153, -716)
        ..close(),
      paint,
    );
    canvas.drawPath(
      Path()
        ..moveTo(659, -295)
        ..lineTo(806, -295)
        ..quadraticBezierTo(830, -295, 830, -271)
        ..lineTo(830, -219)
        ..quadraticBezierTo(830, -195, 806, -195)
        ..lineTo(598, -195)
        ..close(),
      paint,
    );
    paint.color = const Color(0xff91dfc6);
    canvas.drawPath(
      Path()
        ..moveTo(386, -302)
        ..lineTo(596, -685)
        ..quadraticBezierTo(618, -726, 667, -726)
        ..lineTo(814, -726)
        ..quadraticBezierTo(853, -726, 831, -691)
        ..lineTo(527, -210)
        ..quadraticBezierTo(486, -147, 441, -213)
        ..close(),
      paint,
    );
    canvas.restore();
  }

  @override
  bool shouldRepaint(Mark oldDelegate) => false;
}

class Panel extends StatelessWidget {
  const Panel({super.key, required this.child, this.color, this.padding = 20});
  final Widget child;
  final Color? color;
  final double padding;

  @override
  Widget build(BuildContext context) => Material(
    borderRadius: BorderRadius.circular(26),
    clipBehavior: Clip.antiAlias,
    color: color ?? context.colors.surfaceContainer,
    child: Padding(padding: EdgeInsets.all(padding), child: child),
  );
}
