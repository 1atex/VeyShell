import 'package:flutter/material.dart';

import '../models.dart';
import '../ssh.dart';

extension Labels on BuildContext {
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
        'The remote copy changed. Check both versions before replacing your local copy.',
        'Данные на сервере изменились. Сверьте обе версии перед заменой локальной копии.',
      ),
      'rateLimit' => tr(
        'Vault creation limit reached. Retry the upload in an hour.',
        'Достигнут лимит создания хранилищ. Повторите отправку через час.',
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

ThemeData veyTheme(bool dark) {
  Color shade(int a, int b) => Color(0xff000000 | (dark ? a : b));
  final ink = shade(0xd9dfe6, 0x262e35);
  final scheme =
      ColorScheme.fromSeed(
        seedColor: const Color(0xffadc5dc),
        brightness: dark ? Brightness.dark : Brightness.light,
      ).copyWith(
        primary: shade(0xadc5dc, 0x355470),
        onPrimary: shade(0x192e43, 0xfaf9f5),
        primaryContainer: shade(0x324559, 0xd2e0eb),
        onPrimaryContainer: ink,
        secondaryContainer: shade(0x29342d, 0xe6ecdf),
        onSecondaryContainer: ink,
        surface: shade(0x171b20, 0xf1f0eb),
        surfaceContainerLow: shade(0x1c2127, 0xe9e9e5),
        surfaceContainer: shade(0x232930, 0xfaf9f5),
        surfaceContainerHigh: shade(0x2b333d, 0xe3e5e5),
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
