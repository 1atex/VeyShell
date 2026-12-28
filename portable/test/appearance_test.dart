import 'package:flutter_test/flutter_test.dart';
import 'package:veyshell/library.dart';
import 'package:veyshell/ui/workspace.dart';
import 'package:veyshell/ui/style.dart';
import 'vault_test.dart' show Memory, Remote, code;

void main() {
  test(
    'Old devices keep their theme, new choices stay on this device',
    () async {
      final memory = Memory()
        ..state = {
          'schema': 1,
          'entries': [],
          'dark': false,
          'palette': 'ocean',
        };
      final remote = Remote();
      final book = HostLibrary(local: memory, transport: remote);
      await book.load();
      expect(book.appearance, 'light');
      expect(book.compact, false);
      expect(book.terminalPalette, 'match');
      expect(book.terminalFont, 14);
      await book.theme(
        'rose',
        appearance: 'system',
        compact: true,
        terminalFont: 22,
        terminalPalette: 'paper',
      );
      await book.theme(book.palette, russian: true);
      final copy = HostLibrary(local: memory, transport: remote);
      await copy.load();
      expect(copy.appearance, 'system');
      expect(copy.compact, true);
      expect(copy.terminalPalette, 'paper');
      expect(copy.terminalFont, 22);
      expect(copy.palette, 'rose');
      expect(copy.russian, true);
      expect(copy.dirty, false);
      expect(remote.n, 0);
      expect(remote.data, isNull);
      await expectLater(book.theme('mint', terminalFont: 10), code('invalid'));
      await expectLater(book.theme('mint', terminalFont: 23), code('invalid'));
      await expectLater(book.theme('mint', appearance: 'foo'), code('invalid'));
      await expectLater(
        book.theme('mint', terminalPalette: 'foo'),
        code('invalid'),
      );
      expect(book.palette, 'rose');
      memory.locked = true;
      await expectLater(
        book.theme('graphite', compact: false),
        code('storage'),
      );
      expect(book.palette, 'rose');
      expect(book.compact, true);
    },
  );

  test('Contrast of terminal foreground and cursor on each palette', () {
    for (final dark in [true, false]) {
      for (final id in HostLibrary.palettes) {
        final colors = veyTheme(dark, id).colorScheme;
        for (final name in HostLibrary.terminalPalettes) {
          final theme = terminalPalette(colors, name);
          final bg = theme.background.computeLuminance() + .05;
          for (final color in [theme.foreground, theme.cursor]) {
            final ink = color.computeLuminance() + .05;
            expect(
              ink > bg ? ink / bg : bg / ink,
              greaterThanOrEqualTo(4.5),
              reason: '$name $id $dark',
            );
          }
        }
      }
    }
  });
}
