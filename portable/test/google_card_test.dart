import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:veyshell/google.dart';
import 'package:veyshell/library.dart';
import 'package:veyshell/ui/style.dart';
import 'package:veyshell/ui/sync.dart';
import 'vault_test.dart' show Memory, Remote;

const phrase = 'test phrase for demo';
const key = 'vs1.AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8';

class _Account extends GoogleAccount {
  bool backup = false;
  bool saved = false;
  @override
  bool get hasBackup => backup;
  @override
  Future<void> start() async {
    pending = true;
    notifyListeners();
  }

  void signIn() {
    email = 'dev@example.test';
    pending = false;
    notifyListeners();
  }

  @override
  Future<void> save(String passphrase, String recoveryKey) async {
    saved = passphrase == phrase && recoveryKey == key;
    backup = saved;
    notifyListeners();
  }

  @override
  Future<String?> restore(String passphrase) async {
    error = passphrase == phrase ? null : 'wrongPassword';
    notifyListeners();
    return error == null ? key : null;
  }

  @override
  Future<void> remove() async {
    backup = false;
    notifyListeners();
  }
}

class _Book extends HostLibrary {
  _Book() : super(local: Memory(), transport: Remote());
  bool active = false;
  bool? joined;
  @override
  bool get linked => active;
  @override
  int get revision => active ? 1 : 0;
  @override
  Future<String> recoveryKey() async => key;
  @override
  Future<void> joinVault(
    String value, {
    bool replaceDetached = false,
    String? approvedHost,
    bool share = false,
  }) async {
    if (value == key) joined = share;
  }
}

Future<void> show(WidgetTester tester, _Account account, _Book library) async {
  tester.view.physicalSize = const Size(360, 780);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.resetDevicePixelRatio);
  addTearDown(tester.view.resetPhysicalSize);
  await tester.pumpWidget(
    MaterialApp(
      theme: veyTheme(true),
      home: Scaffold(body: SyncPage(library, account: account)),
    ),
  );
  await tester.pumpAndSettle();
}

Future<void> tap(WidgetTester tester, String text) async {
  final item = find.text(text);
  await tester.ensureVisible(item);
  await tester.pumpAndSettle();
  await tester.tap(item);
  await tester.pumpAndSettle();
}

void main() {
  testWidgets('Can cancel sign-in and retry without creating a vault', (
    tester,
  ) async {
    final account = _Account();
    final library = _Book();
    await show(tester, account, library);
    await tester.tap(find.text('Sign in with Google'));
    await tester.pump();
    expect(find.text('Cancel sign-in'), findsOneWidget);
    await tester.tap(find.text('Cancel sign-in'));
    await tester.pumpAndSettle();
    expect(account.pending, false);
    await tester.tap(find.text('Sign in with Google'));
    await tester.pump();
    account.signIn();
    await tester.pumpAndSettle();
    expect(find.text('dev@example.test'), findsOneWidget);
    expect(library.linked, false);
    expect(find.text('Back up recovery key'), findsNothing);
    expect(find.text('Create vault'), findsOneWidget);
  });

  testWidgets('Backup checks password twice and asks to remove only its copy', (
    tester,
  ) async {
    final account = _Account()..signIn();
    final library = _Book()..active = true;
    await show(tester, account, library);
    await tap(tester, 'Back up recovery key');
    final fields = find.byType(TextFormField);
    expect(fields, findsNWidgets(2));
    await tester.enterText(fields.first, 'short');
    await tap(tester, 'Save');
    expect(account.saved, false);
    expect(find.text('Use at least 12 characters'), findsOneWidget);
    await tester.enterText(fields.first, phrase);
    await tester.enterText(fields.last, 'different password');
    await tap(tester, 'Save');
    expect(account.saved, false);
    expect(find.text('Passwords do not match'), findsOneWidget);
    await tester.enterText(fields.last, phrase);
    await tap(tester, 'Save');
    expect(account.saved, true);
    await tap(tester, 'Delete backup');
    await tap(tester, 'Cancel');
    expect(account.hasBackup, true);
    await tap(tester, 'Delete backup');
    await tester.tap(find.widgetWithText(FilledButton, 'Delete backup'));
    await tester.pumpAndSettle();
    expect(account.hasBackup, false);
    expect(library.linked, true);
  });

  testWidgets('Restore keeps key hidden and requires independent SSH consent', (
    tester,
  ) async {
    final account = _Account()
      ..signIn()
      ..backup = true;
    final library = _Book();
    await show(tester, account, library);
    await tap(tester, 'Restore with password');
    await tester.enterText(find.byType(TextFormField), 'wrong');
    await tap(tester, 'Unlock');
    expect(find.textContaining('Check your master password'), findsOneWidget);
    expect(library.joined, isNull);
    await tap(tester, 'Restore with password');
    await tester.enterText(find.byType(TextFormField), phrase);
    await tap(tester, 'Unlock');
    expect(find.text(key), findsNothing);
    expect(find.byType(TextField), findsNothing);
    expect(
      tester.widget<CheckboxListTile>(find.byType(CheckboxListTile)).value,
      false,
    );
    expect(library.joined, isNull);
    await tap(tester, 'Download list');
    expect(library.joined, false);
  });
}
