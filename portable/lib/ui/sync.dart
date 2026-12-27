import 'package:flutter/material.dart';

import '../library.dart';
import 'style.dart';

class SyncPage extends StatefulWidget {
  const SyncPage(this.library, {super.key});
  final HostLibrary library;
  @override
  State<SyncPage> createState() => _SyncPageState();
}

class _SyncPageState extends State<SyncPage> {
  HostLibrary get book => widget.library;
  bool busy = false;
  String? message;
  bool error = false;

  Future<void> run(Future<void> Function() task, String success) async {
    if (busy) return;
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
    await showDialog<void>(
      context: context,
      barrierDismissible: false,
      builder: (c) => AlertDialog(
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

  Future<void> join() async {
    final t = context.tr;
    final success = t('Server list restored.', 'Список серверов восстановлен.');
    final key = await showDialog<String>(
      context: context,
      builder: (c) {
        var text = '';
        return AlertDialog(
          scrollable: true,
          title: Text(t('Link this device', 'Подключить устройство')),
          content: TextField(
            obscureText: true,
            autocorrect: false,
            enableSuggestions: false,
            enableIMEPersonalizedLearning: false,
            onChanged: (s) => text = s,
            decoration: InputDecoration(
              labelText: t('Recovery key', 'Ключ восстановления'),
            ),
          ),
          actions: [
            TextButton(
              onPressed: () => Navigator.pop(c),
              child: Text(t('Cancel', 'Отмена')),
            ),
            FilledButton(
              onPressed: () => Navigator.pop(c, text.trim()),
              child: Text(t('Download list', 'Загрузить список')),
            ),
          ],
        );
      },
    );
    if (!mounted || key == null || key.isEmpty) return;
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
      await run(() => book.joinVault(key, replaceDetached: replace), success);
  }

  @override
  Widget build(BuildContext context) {
    final t = context.tr;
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
                onPressed: busy ? null : start,
                icon: Icon(icon),
                label: Text(name),
              )
            : OutlinedButton.icon(
                onPressed: busy ? null : start,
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
              Panel(
                color: context.colors.primaryContainer,
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    const Icon(Icons.enhanced_encryption_outlined, size: 36),
                    const SizedBox(height: 12),
                    Text(
                      t('Encrypted sync', 'Зашифрованная синхронизация'),
                      style: Theme.of(context).textTheme.headlineSmall,
                    ),
                    const SizedBox(height: 8),
                    Text(
                      t(
                        'Manually sync server names, addresses, ports, groups and usernames. Passwords, private keys and trusted host keys stay on each device.',
                        'Вручную синхронизируйте имена, адреса, порты, группы и логины. Пароли, приватные ключи и отпечатки серверов остаются на каждом устройстве.',
                      ),
                    ),
                  ],
                ),
              ),
              const SizedBox(height: 12),
              if (busy) const LinearProgressIndicator(),
              if (message != null)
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
                          'Upload the encrypted list to VeyShell and show the recovery key? Save the key somewhere private.',
                          'Отправить зашифрованный список на сервер VeyShell и показать ключ восстановления? Сохраните ключ в надёжном месте.',
                        ),
                        () async => reveal(await book.createVault()),
                        t('Vault created.', 'Хранилище создано.'),
                        primary: true,
                      ),
                      OutlinedButton.icon(
                        onPressed: busy || !book.canJoin ? null : join,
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
                      action(
                        Icons.cloud_upload_outlined,
                        t('Upload list', 'Отправить список'),
                        t(
                          'Replace the online list with your encrypted local list? Other devices can download it afterward.',
                          'Заменить список на сервере зашифрованной локальной копией? Другие устройства смогут её скачать.',
                        ),
                        book.push,
                        t('List uploaded.', 'Список отправлен.'),
                        primary: book.dirty,
                      ),
                      action(
                        Icons.cloud_download_outlined,
                        t('Download list', 'Загрузить список'),
                        t(
                          'Replace this device’s server list with the online version? Unsent changes and credentials for removed entries may be lost.',
                          'Заменить список на устройстве данными с сервера? Локальные изменения и пароли удалённых записей могут быть утрачены.',
                        ),
                        () => book.pull(discardLocal: true),
                        t('List downloaded.', 'Список загружен.'),
                        danger: book.dirty,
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
