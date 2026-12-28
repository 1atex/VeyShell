import 'package:flutter/material.dart';

import '../google.dart';
import '../library.dart';
import 'google_card.dart';
import 'pairing.dart';
import 'style.dart';

class SyncPage extends StatefulWidget {
  const SyncPage(this.library, {super.key, this.account});
  final GoogleAccount? account;
  final HostLibrary library;
  @override
  State<SyncPage> createState() => _SyncPageState();
}

class _SyncPageState extends State<SyncPage> {
  HostLibrary get book => widget.library;
  bool busy = false;
  String? message;
  bool error = false;

  String get warning => context.tr(
    'Passwords, OpenSSH private keys and passphrases will be encrypted on this device. Anyone with your recovery key can decrypt them and sign in to your servers.',
    'Пароли, приватные ключи OpenSSH и пароли ключей шифруются на устройстве. Любой, у кого есть ключ восстановления, сможет их прочесть и войти на ваши серверы.',
  );

  Future<void> run(Future<void> Function() task, String success) async {
    if (busy || book.autoBusy) return;
    setState(() {
      busy = true;
      message = null;
    });
    try {
      await task();
      if (mounted)
        setState(() {
          message = success.isEmpty ? null : success;
          error = false;
        });
    } catch (e) {
      if (mounted)
        setState(() {
          message = context.error(e);
          error = true;
        });
    } finally {
      if (mounted) setState(() => busy = false);
    }
  }

  Future<void> reveal(String key) async {
    if (!mounted) return;
    setState(() => busy = false);
    await showPrivateDialog(
      context,
      (c) => AlertDialog(
        scrollable: true,
        title: Text(c.tr('Recovery key', 'Ключ восстановления')),
        content: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Text(
              c.tr(
                'Save this in a password manager. Anyone with this key can read, change or delete your online copy. Never share it.',
                'Сохраните ключ в менеджере паролей. Любой, у кого есть этот ключ, может прочесть, изменить или удалить данные на сервере. Никому его не передавайте.',
              ),
            ),
            const SizedBox(height: 16),
            SelectableText(
              key,
              style: const TextStyle(fontFamily: 'monospace'),
            ),
          ],
        ),
        actions: [
          FilledButton(
            onPressed: () => Navigator.pop(c),
            child: Text(c.tr('Close', 'Закрыть')),
          ),
        ],
      ),
    );
  }

  Future<void> join([String? restored]) async {
    final t = context.tr;
    final success = t('Server list restored.', 'Список серверов восстановлен.');
    var text = restored ?? '';
    var share = false;
    var accepted = false;
    await showPrivateDialog(context, (c) {
      return AlertDialog(
        scrollable: true,
        title: Text(t('Link this device', 'Подключить устройство')),
        content: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            if (restored != null)
              Text(
                t(
                  'Vault key unlocked. Choose whether to include SSH logins on this device.',
                  'Ключ хранилища получен. Выберите, нужны ли данные входа SSH на этом устройстве.',
                ),
              )
            else
              TextField(
                obscureText: true,
                autocorrect: false,
                enableSuggestions: false,
                enableIMEPersonalizedLearning: false,
                onChanged: (s) => text = s,
                decoration: InputDecoration(
                  labelText: t('Recovery key', 'Ключ восстановления'),
                ),
              ),
            StatefulBuilder(
              builder: (c, update) => CheckboxListTile(
                contentPadding: EdgeInsets.zero,
                title: Text(
                  t(
                    'Sync passwords and SSH keys',
                    'Синхронизировать пароли и SSH-ключи',
                  ),
                ),
                subtitle: share ? Text(warning) : null,
                value: share,
                onChanged: (v) => update(() => share = v == true),
              ),
            ),
          ],
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(c),
            child: Text(t('Cancel', 'Отмена')),
          ),
          FilledButton(
            onPressed: () {
              accepted = true;
              Navigator.pop(c);
            },
            child: Text(t('Download list', 'Загрузить список')),
          ),
        ],
      );
    });
    final key = text.trim();
    if (!mounted || !accepted || key.isEmpty || !book.canJoin || book.linked)
      return;
    final replace = book.hosts.isNotEmpty;
    if (replace &&
        !await confirm(
          context,
          t('Reconnect this device?', 'Подключить устройство снова?'),
          t(
            'Only the previous vault can be linked. Its contents will replace this list. Local changes and credentials for removed servers will be lost.',
            'Можно вернуть только прежнее хранилище. Его содержимое заменит этот список. Локальные изменения и данные входа удалённых серверов будут потеряны.',
          ),
          t('Replace list', 'Заменить список'),
          destructive: true,
        ))
      return;
    if (mounted)
      await run(
        () => book.joinVault(key, replaceDetached: replace, share: share),
        success,
      );
  }

  @override
  Widget build(BuildContext context) {
    final t = context.tr;
    final waiting = busy || book.autoBusy;
    final blocked = book.remoteSecrets && !book.syncSecrets;
    final conflict = book.syncConflict;
    Widget action(
      IconData icon,
      String name,
      String detail,
      Future<void> Function() task,
      String success, {
      bool danger = false,
      bool primary = false,
    }) {
      Future<void> start() async {
        if (await confirm(context, name, detail, name, destructive: danger) &&
            mounted) {
          await run(task, success);
        }
      }

      return Padding(
        padding: const EdgeInsets.only(top: 8),
        child: primary
            ? FilledButton.icon(
                onPressed: waiting ? null : start,
                icon: Icon(icon),
                label: Text(name),
              )
            : OutlinedButton.icon(
                onPressed: waiting ? null : start,
                style: danger
                    ? OutlinedButton.styleFrom(
                        foregroundColor: context.colors.error,
                      )
                    : null,
                icon: Icon(icon),
                label: Text(name),
              ),
      );
    }

    return SafeArea(
      child: Align(
        alignment: Alignment.topCenter,
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 580),
          child: ListView(
            padding: const EdgeInsets.all(16),
            children: [
              Row(
                children: [
                  Icon(
                    Icons.enhanced_encryption_outlined,
                    size: 24,
                    color: context.colors.primary,
                  ),
                  const SizedBox(width: 10),
                  Expanded(
                    child: Text(
                      t('Encrypted sync', 'Синхронизация'),
                      style: Theme.of(context).textTheme.titleLarge?.copyWith(
                        fontWeight: FontWeight.w700,
                      ),
                    ),
                  ),
                ],
              ),
              const SizedBox(height: 8),
              Text(
                t(
                  'Profiles are encrypted on this device. Sharing logins is optional. Host fingerprints stay local.',
                  'Профили шифруются на устройстве. Пароли и ключи передаются по желанию. Отпечатки серверов остаются здесь.',
                ),
                style: Theme.of(context).textTheme.bodySmall?.copyWith(
                  color: context.colors.onSurfaceVariant,
                ),
              ),
              const SizedBox(height: 14),
              GoogleCard(
                account: widget.account ?? googleAccount,
                library: book,
                waiting: busy,
                onRestore: join,
              ),
              if (waiting) const LinearProgressIndicator(),
              if (book.syncError != null || blocked)
                Panel(
                  color: context.colors.errorContainer,
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(
                        context.error(
                          book.syncError ??
                              const LibraryError('secretsRequired'),
                        ),
                        style: TextStyle(
                          color: context.colors.onErrorContainer,
                        ),
                      ),
                      if (book.autoSync && !conflict && !blocked)
                        TextButton.icon(
                          icon: const Icon(Icons.refresh),
                          label: Text(t('Retry', 'Повторить')),
                          onPressed: waiting ? null : book.syncNow,
                        ),
                    ],
                  ),
                )
              else if (message != null)
                Semantics(
                  liveRegion: true,
                  child: Panel(
                    color: error
                        ? context.colors.errorContainer
                        : context.colors.secondaryContainer,
                    child: Text(
                      message!,
                      style: TextStyle(
                        color: error
                            ? context.colors.onErrorContainer
                            : context.colors.onSecondaryContainer,
                      ),
                    ),
                  ),
                ),
              const SizedBox(height: 10),
              Panel(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    if (!book.linked) ...[
                      Text(
                        t(
                          'Create or link a vault to sync this device.',
                          'Для синхронизации создайте хранилище или подключитесь к существующему.',
                        ),
                      ),
                      action(
                        Icons.add,
                        t('Create vault', 'Создать хранилище'),
                        t(
                          'Create an encrypted vault and enable automatic sync? Passwords and keys are excluded by default. Keep the recovery key private.',
                          'Создать зашифрованное хранилище и включить автосинхронизацию? По умолчанию пароли и ключи остаются на устройстве. Сохраните ключ восстановления в надёжном месте.',
                        ),
                        () async => reveal(await book.createVault()),
                        t('Vault created.', 'Хранилище создано.'),
                        primary: true,
                      ),
                      OutlinedButton.icon(
                        onPressed: waiting || !book.canJoin ? null : join,
                        icon: const Icon(Icons.link),
                        label: Text(t('Link with key', 'Подключить по ключу')),
                      ),
                      if (!book.canJoin)
                        Text(
                          t(
                            'A recovery key can only be imported into an empty list.',
                            'Подключить существующее хранилище можно только с пустым локальным списком.',
                          ),
                        ),
                    ] else ...[
                      if (book.revision == 0)
                        Text(
                          t(
                            'Vault creation unconfirmed. Retry upload or download the list.',
                            'Создание не подтверждено. Повторите отправку или получите данные.',
                          ),
                        ),
                      Text(
                        t(
                          'Revision ${book.revision}',
                          'Версия ${book.revision}',
                        ),
                        style: Theme.of(context).textTheme.titleLarge,
                      ),
                      Text(
                        book.dirty
                            ? t('Unsent changes', 'Есть локальные изменения')
                            : t('No unsent changes', 'Нет локальных изменений'),
                      ),
                      if (book.revision > 0)
                        action(
                          Icons.qr_code_2_rounded,
                          t('Show pairing QR', 'Показать QR-код'),
                          t(
                            'This QR contains your permanent recovery key. Anyone who scans or photographs it can read, change or delete your vault, including any shared SSH logins. Only show it to your own device. The image hides after one minute, but the key stays valid.',
                            'В QR-коде постоянный ключ восстановления. Любой, кто отсканирует или сфотографирует код, сможет прочесть, изменить или удалить хранилище, включая сохранённые в нём данные SSH. Показывайте код только своему устройству. Через минуту изображение скроется, но ключ продолжит действовать.',
                          ),
                          () async {
                            final key = await book.recoveryKey();
                            if (!context.mounted) return;
                            setState(() => busy = false);
                            await showPairingCode(context, key);
                          },
                          '',
                        ),
                      const SizedBox(height: 8),
                      SwitchListTile.adaptive(
                        contentPadding: EdgeInsets.zero,
                        value: book.autoSync,
                        title: Text(t('Automatic sync', 'Автосинхронизация')),
                        subtitle: Text(
                          t(
                            'On launch, on edits and every minute while active.',
                            'При запуске, после правок и раз в минуту в активном окне.',
                          ),
                        ),
                        onChanged: waiting
                            ? null
                            : (v) => run(() => book.setAuto(v), ''),
                      ),
                      SwitchListTile.adaptive(
                        contentPadding: EdgeInsets.zero,
                        value: book.syncSecrets,
                        title: Text(
                          t('Passwords and SSH keys', 'Пароли и SSH-ключи'),
                        ),
                        subtitle: Text(
                          book.syncSecrets
                              ? t(
                                  'Included in the encrypted vault.',
                                  'Включены в зашифрованную копию.',
                                )
                              : t(
                                  'Keep login details on this device.',
                                  'Хранить данные входа только на устройстве.',
                                ),
                        ),
                        onChanged: waiting
                            ? null
                            : (v) async {
                                final ok = await confirm(
                                  context,
                                  v
                                      ? t(
                                          'Share logins?',
                                          'Передавать данные входа?',
                                        )
                                      : t(
                                          'Stop sharing logins?',
                                          'Остановить передачу?',
                                        ),
                                  v
                                      ? warning
                                      : t(
                                          'Existing encrypted login details remain online. Uploads to a vault containing logins will pause.',
                                          'Сохранённые в облаке данные входа останутся там. Отправка новых данных в такое хранилище приостановится.',
                                        ),
                                  v
                                      ? t('Enable', 'Включить')
                                      : t('Disable', 'Выключить'),
                                );
                                if (ok && mounted)
                                  await run(() => book.setSecrets(v), '');
                              },
                      ),
                      const Divider(),
                      if (!blocked)
                        action(
                          Icons.cloud_upload_outlined,
                          conflict
                              ? t(
                                  'Keep this device’s copy',
                                  'Оставить данные устройства',
                                )
                              : t('Upload list', 'Отправить список'),
                          book.syncSecrets
                              ? t(
                                  'Replace all online profiles, passwords and keys with this device’s copy? Other devices may download the changes.',
                                  'Заменить все профили, пароли и ключи в облаке этой локальной копией? Изменения могут получить другие устройства.',
                                )
                              : t(
                                  'Replace the online list with your encrypted local list?',
                                  'Заменить список на сервере зашифрованной локальной копией?',
                                ),
                          () => book.push(force: conflict),
                          t('List uploaded.', 'Список отправлен.'),
                          primary: book.dirty && !conflict,
                          danger: conflict,
                        ),
                      action(
                        Icons.cloud_download_outlined,
                        conflict
                            ? t('Keep online copy', 'Оставить данные из облака')
                            : t('Download list', 'Загрузить список'),
                        t(
                          'Replace local profiles with the online copy? Unsent edits and logins for removed servers will be lost. Shared passwords and keys will replace local ones if login sync is on.',
                          'Заменить локальные профили данными из облака? Несохранённые изменения и доступы удалённых серверов будут потеряны. При включённой передаче пароли и ключи тоже заменятся.',
                        ),
                        () => book.pull(discardLocal: true),
                        t('List downloaded.', 'Список загружен.'),
                        danger: book.dirty || conflict,
                      ),
                      action(
                        Icons.key,
                        t('Show recovery key', 'Показать ключ'),
                        t(
                          'Make sure no one can see your screen.',
                          'Убедитесь, что никто не видит ваш экран.',
                        ),
                        () async => reveal(await book.recoveryKey()),
                        '',
                      ),
                      action(
                        Icons.link_off,
                        t('Unlink device', 'Отключить устройство'),
                        t(
                          'Keep your local list and remove the sync key here. You will need the key to reconnect.',
                          'Локальные записи сохранятся, ключ будет удалён с устройства. Для повторного подключения понадобится ключ.',
                        ),
                        book.unlink,
                        t('Device unlinked.', 'Устройство отключено.'),
                        danger: true,
                      ),
                      action(
                        Icons.delete_outline,
                        t('Delete online copy', 'Удалить копию с сервера'),
                        t(
                          'Permanently remove the remote vault for every device? Local profiles stay here.',
                          'Навсегда удалить хранилище с сервера для всех устройств? Локальные профили останутся.',
                        ),
                        book.deleteVault,
                        t('Online copy deleted.', 'Копия удалена.'),
                        danger: true,
                      ),
                    ],
                  ],
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}
