import 'package:flutter/material.dart';
import '../library.dart';
import 'pairing.dart';
import 'style.dart';

typedef _Device = ({String tag, String label});

class DeviceAccess extends StatefulWidget {
  const DeviceAccess(this.book, {super.key});
  final HostLibrary book;
  @override
  State<DeviceAccess> createState() => _DeviceAccessState();
}

class _DeviceAccessState extends State<DeviceAccess> {
  HostLibrary get book => widget.book;
  List<_Device>? devices;
  bool busy = false;
  String? failure, notice;

  @override
  void initState() {
    super.initState();
    if (book.owner) {
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted) run(refresh);
      });
    }
  }

  // Stop the progress animation while awaiting user interaction.
  void idle() {
    if (mounted) setState(() => busy = false);
  }

  Future<void> run(Future<void> Function() task) async {
    if (busy) return;
    setState(() {
      failure = notice = null;
      busy = true;
    });
    try {
      await task();
    } catch (e) {
      if (mounted) failure = context.error(e);
    } finally {
      if (mounted) setState(() => busy = false);
    }
  }

  Future<void> refresh() async {
    devices = null;
    devices = await book.devices();
  }

  Future<void> migrate() async {
    final t = context.tr;
    final code = await book.prepareOwnerKey();
    if (!mounted) return;
    idle();
    var saved = false;
    await showPrivateDialog(
      context,
      (c) => AlertDialog(
        scrollable: true,
        title: Text(t('Save your owner key', 'Сохраните ключ владельца')),
        content: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          mainAxisSize: MainAxisSize.min,
          children: [
            Text(
              t(
                'Store this in a password manager before continuing. This key controls the entire vault. Never use it to pair a second device.',
                'Сначала сохраните ключ в менеджере паролей. Он даёт полный контроль над хранилищем. Для остальных устройств выпустите отдельные коды.',
              ),
            ),
            const SizedBox(height: 16),
            SelectableText(
              code,
              style: const TextStyle(fontFamily: 'monospace'),
            ),
            const SizedBox(height: 16),
            Text(
              t(
                'Old keys and backups of those keys will stop working. If the connection drops, keep this key to recover access.',
                'Старые ключи и их резервные копии перестанут работать. Сохраните этот ключ даже в случае обрыва связи.',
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
              saved = true;
              Navigator.pop(c);
            },
            child: Text(t('Key saved, enable', 'Ключ сохранён, включить')),
          ),
        ],
      ),
    );
    if (!mounted || !saved) return;
    setState(() => busy = true);
    await book.enableDevices(code);
    notice = t(
      'Previous keys have been disabled. Pair each device separately.',
      'Старые ключи отключены. Подключите каждое устройство отдельно.',
    );
    await refresh();
  }

  Future<void> add() async {
    final t = context.tr;
    var name = '';
    idle();
    final accepted = await showDialog<bool>(
      context: context,
      builder: (c) => AlertDialog(
        scrollable: true,
        title: Text(t('Add a device', 'Добавить устройство')),
        content: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Text(
              t(
                'The code grants read and write access, including any logins in the vault. Use one code per device.',
                'Код разрешает читать и менять книгу, включая данные входа в ней. Выпускайте отдельный код для каждого устройства.',
              ),
            ),
            const SizedBox(height: 12),
            TextField(
              autofocus: true,
              autocorrect: false,
              enableSuggestions: false,
              maxLength: 64,
              onChanged: (v) => name = v.trim(),
              decoration: InputDecoration(
                labelText: t('Device name', 'Имя устройства'),
                hintText: t('Work laptop', 'Рабочий ноутбук'),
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
            onPressed: () => Navigator.pop(c, true),
            child: Text(t('Create code', 'Создать код')),
          ),
        ],
      ),
    );
    if (!mounted || accepted != true) return;
    setState(() => busy = true);
    final key = await book.addDevice(name);
    idle();
    devices = null;
    if (mounted) await showPairingCode(context, key, device: name);
    if (mounted) await refresh();
  }

  Future<void> revoke(_Device device) async {
    final t = context.tr;
    idle();
    final label = device.label;
    if (!await confirm(
          context,
          t('Revoke access?', 'Отозвать доступ?'),
          t(
            '“$label” and any copies of this code will lose access. Other devices stay connected. Previously saved data stays on that device. Rotate SSH credentials if it was lost.',
            '«$label» и все копии его кода потеряют доступ. Другие устройства останутся подключёнными. Скачанные данные сохранятся. Если устройство потеряно, смените пароли и ключи SSH.',
          ),
          t('Revoke access', 'Отозвать доступ'),
          destructive: true,
        ) ||
        !mounted)
      return;
    setState(() => busy = true);
    await book.revokeDevice(device.tag);
    notice = t('Access revoked for “$label”.', 'Доступ «$label» отозван.');
    await refresh();
  }

  @override
  Widget build(BuildContext context) {
    final t = context.tr;
    final colors = context.colors;
    return Scaffold(
      appBar: AppBar(title: Text(t('Devices', 'Устройства'))),
      body: Align(
        alignment: Alignment.topCenter,
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 580),
          child: ListView(
            padding: const EdgeInsets.all(16),
            children: [
              if (busy) const LinearProgressIndicator(),
              if (failure != null || notice != null)
                Padding(
                  padding: const EdgeInsets.only(bottom: 14),
                  child: Text(
                    failure ?? notice!,
                    style: TextStyle(
                      color: failure != null ? colors.error : colors.primary,
                    ),
                  ),
                ),
              if (!book.managed) ...[
                Icon(Icons.devices_rounded, size: 56, color: colors.primary),
                const SizedBox(height: 18),
                Text(
                  t(
                    'One code per device',
                    'Отдельный код для каждого устройства',
                  ),
                  style: Theme.of(context).textTheme.titleLarge,
                ),
                const SizedBox(height: 12),
                Text(
                  t(
                    'This device becomes the owner. You can disconnect a lost phone while keeping your other devices in sync. Update your clients and self-hosted server first.',
                    'Это устройство станет владельцем. Если потеряете телефон, сможете отключить его отдельно. Сначала обновите приложения и свой сервер синхронизации.',
                  ),
                ),
                const SizedBox(height: 12),
                Text(
                  t(
                    'You will need to reconnect every other device once. The shared key, old QR codes and any previous Google key backup will stop working.',
                    'Остальные устройства нужно будет подключить заново один раз. Общий ключ, старые QR-коды и прежняя копия ключа в Google перестанут работать.',
                  ),
                ),
                const SizedBox(height: 24),
                FilledButton.icon(
                  onPressed: busy ? null : () => run(migrate),
                  icon: const Icon(Icons.shield_outlined),
                  label: Text(t('Set up device access', 'Настроить доступ')),
                ),
              ] else if (book.owner) ...[
                ListTile(
                  contentPadding: EdgeInsets.zero,
                  leading: Icon(
                    Icons.admin_panel_settings_outlined,
                    color: colors.primary,
                  ),
                  title: Text(t('This device', 'Это устройство')),
                  subtitle: Text(
                    t('Owner · Full access', 'Владелец · Полный доступ'),
                  ),
                  trailing: IconButton(
                    onPressed: busy ? null : () => run(refresh),
                    tooltip: t('Refresh', 'Обновить'),
                    icon: const Icon(Icons.refresh),
                  ),
                ),
                const Divider(),
                if (devices != null) ...[
                  Text(
                    t(
                      'Access codes · ${devices!.length}/15',
                      'Коды доступа · ${devices!.length}/15',
                    ),
                    style: Theme.of(context).textTheme.titleMedium,
                  ),
                  const SizedBox(height: 8),
                  for (final d in devices!)
                    Card(
                      child: ListTile(
                        title: Text(d.label),
                        subtitle: Text(
                          d.tag.substring(0, 8),
                          textDirection: TextDirection.ltr,
                        ),
                        trailing: Row(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            IconButton(
                              tooltip: t('Show code', 'Показать код'),
                              icon: const Icon(Icons.qr_code_2),
                              onPressed: busy
                                  ? null
                                  : () => run(() async {
                                      final key = await book.deviceCode(d.tag);
                                      idle();
                                      if (context.mounted)
                                        await showPairingCode(
                                          context,
                                          key,
                                          device: d.label,
                                        );
                                    }),
                            ),
                            IconButton(
                              tooltip: t('Revoke access', 'Отозвать доступ'),
                              icon: Icon(Icons.link_off, color: colors.error),
                              onPressed: busy
                                  ? null
                                  : () => run(() => revoke(d)),
                            ),
                          ],
                        ),
                      ),
                    ),
                  const SizedBox(height: 10),
                  FilledButton.icon(
                    onPressed: busy || devices!.length >= 15
                        ? null
                        : () => run(add),
                    icon: const Icon(Icons.add),
                    label: Text(t('Add device', 'Добавить устройство')),
                  ),
                  const SizedBox(height: 12),
                  Text(
                    t(
                      'Each code remains valid until revoked. A code can be copied, so this list shows grants, not active sessions.',
                      'Каждый код действует до отзыва. Коды можно копировать, поэтому здесь видны выданные доступы, а не активные сеансы.',
                    ),
                  ),
                ],
              ] else ...[
                Text(t('Linked by the owner', 'Подключено владельцем')),
                Text(
                  book.deviceTag?.substring(0, 8) ?? '',
                  textDirection: TextDirection.ltr,
                ),
              ],
            ],
          ),
        ),
      ),
    );
  }
}
