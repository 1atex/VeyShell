import 'dart:convert';

import 'package:flutter/material.dart';

import '../google.dart';
import '../library.dart';
import 'pairing.dart';
import 'style.dart';

/// The account protects a second copy of the recovery key. Only the ordinary
/// vault-link flow can import profiles or grant access to SSH credentials.
class GoogleCard extends StatelessWidget {
  const GoogleCard({
    super.key,
    required this.account,
    required this.library,
    required this.waiting,
    required this.onRestore,
  });
  final GoogleAccount account;
  final HostLibrary library;
  final bool waiting;
  final Future<void> Function(String key) onRestore;

  Future<void> unlock(BuildContext context, {required bool saving}) async {
    final email = account.email;
    String? passphrase;
    await showPrivateDialog(
      context,
      (c) => _PasswordDialog(
        saving: saving,
        email: email,
        submit: (v) {
          passphrase = v;
          Navigator.of(c).pop();
        },
      ),
    );
    if (!context.mounted ||
        passphrase == null ||
        email.isEmpty ||
        account.email != email ||
        account.busy)
      return;
    try {
      if (saving) {
        final key = await library.recoveryKey();
        if (context.mounted && account.email == email && !account.hasBackup) {
          await account.save(passphrase!, key);
        }
      } else {
        final key = await account.restore(passphrase!);
        if (key != null &&
            context.mounted &&
            account.email == email &&
            !library.linked &&
            library.canJoin) {
          await onRestore(key);
        }
      }
    } catch (e) {
      if (context.mounted) context.notify(context.error(e));
    } finally {
      passphrase = null;
    }
  }

  Future<void> remove(BuildContext context) async {
    final t = context.tr;
    final email = account.email;
    if (await confirm(
          context,
          t('Delete the backup?', 'Удалить резервную копию?'),
          t(
            'Only the recovery key backup for $email will be removed. Keep your recovery key to access the vault on another device.',
            'Удалится только копия ключа для $email. Сохраните сам ключ, чтобы подключить хранилище на другом устройстве.',
          ),
          t('Delete backup', 'Удалить копию'),
          destructive: true,
        ) &&
        context.mounted &&
        account.email == email &&
        !account.busy &&
        account.hasBackup) {
      await account.remove();
    }
  }

  String error(BuildContext c) {
    final t = c.tr;
    return switch (account.error) {
      'expired' => t(
        'Session expired. Sign in again.',
        'Сеанс истёк. Войдите снова.',
      ),
      'wrongPassword' => t(
        'Could not unlock the key. Check your master password.',
        'Не удалось открыть ключ. Проверьте мастер-пароль.',
      ),
      'conflict' => t(
        'Backup changed. Sign in again to check it.',
        'Копия изменилась. Войдите снова для проверки.',
      ),
      'unavailable' => t(
        'Google sign-in is unavailable. You can still link with a recovery key.',
        'Вход через Google недоступен. Можно подключиться по ключу восстановления.',
      ),
      'offline' => t(
        'Connection failed. Check your network and try again.',
        'Нет соединения. Проверьте сеть и повторите.',
      ),
      _ => t(
        'Could not complete the request. Please try again.',
        'Не удалось выполнить запрос. Попробуйте ещё раз.',
      ),
    };
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: account,
    builder: (c, _) {
      final t = c.tr;
      final signedIn = account.email.isNotEmpty;
      final backup = account.hasBackup;
      final disabled = waiting || account.busy;
      final linked = library.linked;
      return Panel(
        padding: 16,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            if (signedIn) ...[
              Row(
                children: [
                  CircleAvatar(
                    backgroundColor: c.colors.primaryContainer,
                    child: Icon(
                      Icons.verified_user_outlined,
                      color: c.colors.primary,
                    ),
                  ),
                  const SizedBox(width: 10),
                  Expanded(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Text(
                          account.email,
                          style: Theme.of(c).textTheme.titleSmall,
                        ),
                        Text(
                          t('Google · 15 min session', 'Google · сеанс 15 мин'),
                          style: Theme.of(c).textTheme.bodySmall?.copyWith(
                            color: c.colors.onSurfaceVariant,
                          ),
                        ),
                      ],
                    ),
                  ),
                  IconButton(
                    onPressed: account.busy ? null : account.logout,
                    tooltip: t('Sign out', 'Выйти'),
                    icon: const Icon(Icons.logout_rounded),
                  ),
                ],
              ),
              const SizedBox(height: 12),
              Text(
                backup
                    ? t(
                        'Encrypted key backup available',
                        'Есть зашифрованная копия ключа',
                      )
                    : t('No key backup', 'Копии ключа пока нет'),
                style: Theme.of(c).textTheme.titleSmall,
              ),
              const SizedBox(height: 6),
              if (backup && !linked && library.canJoin)
                FilledButton.icon(
                  onPressed: disabled ? null : () => unlock(c, saving: false),
                  icon: const Icon(Icons.lock_open_outlined),
                  label: Text(
                    t('Restore with password', 'Вернуть по мастер-паролю'),
                  ),
                )
              else if (backup && !linked)
                Text(
                  t(
                    'To restore, use an empty server list.',
                    'Для восстановления нужен пустой список серверов.',
                  ),
                )
              else if (!backup && linked && library.revision > 0)
                FilledButton.tonalIcon(
                  onPressed: disabled ? null : () => unlock(c, saving: true),
                  icon: const Icon(Icons.key_rounded),
                  label: Text(
                    t('Back up recovery key', 'Сохранить копию ключа'),
                  ),
                )
              else if (!backup)
                Text(
                  t(
                    'Create or link a vault first to back up its key.',
                    'Чтобы сохранить ключ, сначала создайте или подключите хранилище.',
                  ),
                ),
              if (backup)
                Align(
                  alignment: Alignment.centerLeft,
                  child: TextButton.icon(
                    onPressed: disabled ? null : () => remove(c),
                    icon: const Icon(Icons.delete_outline, size: 18),
                    label: Text(t('Delete backup', 'Удалить копию')),
                    style: TextButton.styleFrom(
                      foregroundColor: c.colors.error,
                    ),
                  ),
                ),
            ] else if (account.pending) ...[
              Text(
                t(
                  'Finish signing in through your browser.',
                  'Завершите вход в браузере.',
                ),
                style: Theme.of(c).textTheme.titleSmall,
              ),
              const SizedBox(height: 10),
              const LinearProgressIndicator(),
              TextButton(
                onPressed: account.cancel,
                child: Text(t('Cancel sign-in', 'Отменить вход')),
              ),
            ] else ...[
              FilledButton.tonalIcon(
                onPressed: disabled ? null : account.start,
                icon: const Icon(Icons.login_rounded),
                label: Text(t('Sign in with Google', 'Войти через Google')),
              ),
              const SizedBox(height: 6),
              Text(
                t(
                  'Optional. Back up or restore your vault key with a master password.',
                  'По желанию. Сохраните или восстановите ключ хранилища по мастер-паролю.',
                ),
                textAlign: TextAlign.center,
                style: Theme.of(c).textTheme.bodySmall?.copyWith(
                  color: c.colors.onSurfaceVariant,
                ),
              ),
            ],
            if (account.busy && !account.pending)
              const LinearProgressIndicator(),
            if (account.error != null)
              Semantics(
                liveRegion: true,
                child: Padding(
                  padding: const EdgeInsets.only(top: 10),
                  child: Text(
                    error(c),
                    style: TextStyle(color: c.colors.error),
                  ),
                ),
              ),
          ],
        ),
      );
    },
  );
}

class _PasswordDialog extends StatefulWidget {
  const _PasswordDialog({
    required this.saving,
    required this.email,
    required this.submit,
  });
  final bool saving;
  final String email;
  final ValueChanged<String> submit;
  @override
  State<_PasswordDialog> createState() => _PasswordDialogState();
}

class _PasswordDialogState extends State<_PasswordDialog> {
  final form = GlobalKey<FormState>();
  final password = TextEditingController();
  @override
  void dispose() {
    password.dispose();
    super.dispose();
  }

  void submit() {
    if (form.currentState!.validate()) widget.submit(password.text);
  }

  @override
  Widget build(BuildContext context) {
    final t = context.tr;
    Widget field({bool repeat = false}) => TextFormField(
      controller: repeat ? null : password,
      obscureText: true,
      autocorrect: false,
      enableSuggestions: false,
      enableIMEPersonalizedLearning: false,
      autofillHints: null,
      textInputAction: widget.saving && !repeat
          ? TextInputAction.next
          : TextInputAction.done,
      onFieldSubmitted: widget.saving && !repeat ? null : (_) => submit(),
      decoration: InputDecoration(
        labelText: repeat
            ? t('Repeat password', 'Повторите пароль')
            : t('Master password', 'Мастер-пароль'),
        errorMaxLines: 3,
      ),
      validator: (v) {
        if (repeat && v != password.text)
          return t('Passwords do not match', 'Пароли не совпадают');
        if (v == null || v.trim().isEmpty)
          return t('Enter a password', 'Введите пароль');
        if (utf8.encode(v).length > 1024)
          return t('Password exceeds 1024 bytes', 'Пароль длиннее 1024 байт');
        if (widget.saving && v.runes.length < 12)
          return t('Use at least 12 characters', 'Минимум 12 символов');
        return null;
      },
    );
    return AlertDialog(
      scrollable: true,
      title: Text(
        widget.saving
            ? t('Back up recovery key', 'Сохранить копию ключа')
            : t('Unlock backup', 'Открыть копию'),
      ),
      content: Form(
        key: form,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(widget.email, style: Theme.of(context).textTheme.titleSmall),
            const SizedBox(height: 10),
            Text(
              widget.saving
                  ? t(
                      'Choose a separate master password of at least 12 characters. Keep it safe. Google cannot reset it.',
                      'Придумайте отдельный мастер-пароль от 12 символов. Сохраните его. Google не сможет его сбросить.',
                    )
                  : t(
                      'Enter the master password you set in VeyShell. Never enter your Google password here.',
                      'Введите мастер-пароль от копии в VeyShell. Пароль от Google сюда вводить нельзя.',
                    ),
            ),
            const SizedBox(height: 18),
            field(),
            if (widget.saving) ...[
              const SizedBox(height: 10),
              field(repeat: true),
            ],
          ],
        ),
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.pop(context),
          child: Text(t('Cancel', 'Отмена')),
        ),
        FilledButton(
          onPressed: submit,
          child: Text(
            widget.saving ? t('Save', 'Сохранить') : t('Unlock', 'Открыть'),
          ),
        ),
      ],
    );
  }
}
