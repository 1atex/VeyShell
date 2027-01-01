import 'package:flutter_test/flutter_test.dart';
import 'package:veyshell/library.dart';
import 'package:veyshell/main.dart' show AppleHostAccess, AppleProfile;
import 'package:veyshell/models.dart';
import 'vault_test.dart' show Memory, Remote, demo, fake, code;

void main() {
  late HostLibrary book;
  setUp(() async {
    book = HostLibrary(local: Memory(), transport: Remote());
    await book.load();
    await book.save(demo, fake);
    await book.pin(demo.id, 'local-pin');
  });
  tearDown(() => book.dispose());

  test(
    'iOS only reveals the fingerprint on request and keeps it when forgetting',
    () async {
      final snapshot = book.hosts.single.appleProfile;
      expect(
        snapshot.keys,
        unorderedEquals([...demo.profile().keys, 'version']),
      );
      expect(await book.appleAccess(snapshot), {
        'fingerprint': 'local-pin',
        'saved': true,
        'shared': false,
      });
      await book.appleForget({...snapshot, 'shared': false});
      expect(book.hosts.single.profile(), demo.profile());
      expect(book.hosts.single.fingerprint, 'local-pin');
      expect((await book.credentials(demo.id)).empty, isTrue);
      final current = book.hosts.single.appleProfile;
      expect((await book.appleAccess(current))['saved'], isFalse);
      await expectLater(book.appleAccess(snapshot), code('staleEditor'));
    },
  );

  test(
    'iOS refuses stale confirmation even for a credential-only update',
    () async {
      final snapshot = book.hosts.single.appleProfile;
      await book.save(demo, const Credentials(password: 'new-local'));
      await expectLater(
        book.appleForget({...snapshot, 'shared': false}),
        code('staleEditor'),
      );
      expect((await book.credentials(demo.id)).password, 'new-local');
      await book.remove(demo.id);
      await expectLater(book.appleAccess(snapshot), code('staleEditor'));
    },
  );

  test(
    'iOS requires matching sync scope and marks shared removal for sync',
    () async {
      await book.save(demo, const Credentials(password: 'test-login'));
      await book.createVault(share: true);
      final snapshot = book.hosts.single.appleProfile;
      expect((await book.appleAccess(snapshot))['shared'], isTrue);
      await expectLater(
        book.appleForget({...snapshot, 'shared': false}),
        code('staleEditor'),
      );
      expect((await book.credentials(demo.id)).empty, isFalse);
      await book.appleForget({...snapshot, 'shared': true});
      expect(book.dirty, isTrue);
      expect(book.hosts.single.fingerprint, 'local-pin');
      expect((await book.credentials(demo.id)).empty, isTrue);
    },
  );
}
