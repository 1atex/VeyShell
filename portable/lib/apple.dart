part of 'main.dart';

const _channel = MethodChannel('tech.veyshell.client/home');

// Never publish a login secret, fingerprint or recovery code in a snapshot.
// Recovery codes only cross the bridge on explicit create/reveal/join.
extension _AppleHome on _HomeState {
  void _updateHome(bool visible) {
    final state = {
      'visible': visible,
      'ru': context.ru,
      'dark': context.colors.brightness == Brightness.dark,
      'hosts': [for (final h in book.hosts) h.profile()],
      'sessions': sessions.keys.toList(),
      'dirty': book.dirty,
      'revision': book.revision,
      'canJoin': book.canJoin,
      'linked': book.linked,
      'managed': book.managed,
      'owner': book.owner,
      'deviceTag': book.deviceTag,
      'selfHost': book.selfHost,
      'palette': book.palette,
      'appearance': book.appearance,
      'compact': book.compact,
      'terminalFont': book.terminalFont,
      'terminalPalette': book.terminalPalette,
      'accountEmail': googleAccount.email,
      'googleAvailable': googleAccount.error != 'unavailable',
      'googlePending': googleAccount.pending,
      'googleBusy': googleAccount.busy,
      'googleBackup': googleAccount.hasBackup,
      'googleError': googleAccount.error,
      'syncConflict': book.syncConflict,
      'syncSecrets': book.syncSecrets,
      'remoteSecrets': book.remoteSecrets,
      'autoSync': book.autoSync,
      'autoBusy': book.autoBusy,
      'syncError': book.syncError == null
          ? null
          : context.error(book.syncError!),
      if (visible && _notice != null) 'error': _notice,
      if (visible && _nativeSync != null) 'sync': _nativeSync,
    };
    final stamp = jsonEncode(state);
    if (_lastHome == stamp) return;
    _lastHome = stamp;
    if (visible) {
      _nativeSync = null;
      _notice = null;
    }
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) unawaited(_channel.invokeMethod<void>('state', state));
    });
  }

  Future<dynamic> _handleHome(MethodCall call) async {
    final a = Map<String, dynamic>.from(call.arguments as Map);
    final id = a['id'] as String? ?? '';
    Host existing() => book.hosts.firstWhere((h) => h.id == id);
    try {
      if ((book.selfHost != null || (book.managed && !book.owner)) &&
          call.method.startsWith('google') &&
          call.method != 'googleCancel' &&
          call.method != 'googleLogout') {
        throw const LibraryError('selfHost');
      }
      switch (call.method) {
        case 'connect':
          await _connect(existing(), a['sftp'] == true);
          break;
        case 'save':
          final before = id.isEmpty ? null : existing();
          if (before != null) {
            final original = Map<String, dynamic>.from(a['original'] as Map);
            if (!before.profile().entries.every(
              (e) => original[e.key] == e.value,
            )) {
              throw const LibraryError('staleEditor');
            }
          }
          final host = Host.fromProfile({
            ...a,
            'id': id.isEmpty ? book.newId() : id,
          });
          await book.save(
            host,
            await book.credentials(host.id),
            expected: before,
          );
          break;
        case 'remove':
          final removing = existing();
          if (!removing.profile().entries.every((e) => a[e.key] == e.value)) {
            throw const LibraryError('staleEditor');
          }
          await book.remove(removing.id, expected: removing);
          break;
        case 'settings':
          await book.theme(
            book.palette,
            dark: a['dark'] as bool,
            russian: context.ru != a['ru'] ? a['ru'] as bool : null,
          );
          break;
        case 'theme':
          await book.theme(
            a['palette'] as String? ?? book.palette,
            appearance: a['appearance'] as String?,
            compact: a['compact'] as bool?,
            terminalFont: a['terminalFont'] as int?,
            terminalPalette: a['terminalPalette'] as String?,
            russian: a['ru'] as bool?,
          );
          break;
        case 'googleStart':
          unawaited(googleAccount.start());
          break;
        case 'googleCancel':
          googleAccount.cancel();
          break;
        case 'googleLogout':
          await googleAccount.logout();
          break;
        case 'googleSave':
          await googleAccount.save(
            a['password'] as String,
            await book.recoveryKey(),
          );
          break;
        case 'googleRemove':
          await googleAccount.remove();
          break;
        case 'googleRestore':
          return await googleAccount.restore(a['password'] as String);
        case 'setAuto':
          await book.setAuto(a['enabled'] == true);
          break;
        case 'setSecrets':
          await book.setSecrets(a['enabled'] == true);
          break;
        case 'syncNow':
          await book.syncNow();
          break;
        case 'inspectServer':
          // Parse locally. Only the canonical hostname can reach the confirmation.
          return a['creating'] == true
              ? parseSetup(a['value'] as String).authority
              : recoveryHost(a['value'] as String);
        case 'create':
          if (a['approvedHost'] != null) googleAccount.cancel();
          return await book.createVault(
            share: a['enabled'] == true,
            setup: a['setup'] as String?,
            approvedHost: a['approvedHost'] as String?,
          );
        case 'prepareOwnerKey':
          return await book.prepareOwnerKey();
        case 'enableDevices':
          await book.enableDevices(a['key'] as String);
          break;
        case 'devices':
          return [
            for (final device in await book.devices())
              {'tag': device.tag, 'label': device.label},
          ];
        case 'addDevice':
          return await book.addDevice(a['label'] as String);
        case 'deviceCode':
          return await book.deviceCode(a['tag'] as String);
        case 'revokeDevice':
          await book.revokeDevice(a['tag'] as String);
          break;
        case 'reveal':
          return await book.recoveryKey();
        case 'join':
          if (a['approvedHost'] != null) googleAccount.cancel();
          await book.joinVault(
            a['key'] as String,
            approvedHost: a['approvedHost'] as String?,
            replaceDetached: a['replaceDetached'] == true,
            share: a['enabled'] == true,
          );
          break;
        case 'push':
          await book.push(force: a['force'] == true);
          break;
        case 'pull':
          await book.pull(discardLocal: a['discardLocal'] == true);
          break;
        case 'unlink':
          await book.unlink();
          break;
        case 'deleteVault':
          await book.deleteVault();
          break;
        default:
          throw const LibraryError('invalid');
      }
    } catch (e) {
      throw PlatformException(
        code: 'operation',
        message: mounted ? context.error(e) : null,
      );
    }
    return null;
  }
}
