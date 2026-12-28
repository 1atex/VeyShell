import 'dart:convert';
import 'dart:typed_data';

import 'package:file_picker/file_picker.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../library.dart';
import '../models.dart';
import '../picker.dart';
import 'style.dart';

String address(Host h) => h.host.contains(':')
    ? '${h.user}@[${h.host}]:${h.port}'
    : '${h.user}@${h.host}:${h.port}';

class ProfileEditor extends StatefulWidget {
  const ProfileEditor(this.library, {this.host, super.key});
  final HostLibrary library;
  final Host? host;

  @override
  State<ProfileEditor> createState() => _ProfileEditorState();
}

class _ProfileEditorState extends State<ProfileEditor> {
  late final _name = TextEditingController(text: widget.host?.name);
  late final _address = TextEditingController(text: widget.host?.host);
  late final _port = TextEditingController(
    text: (widget.host?.port ?? 22).toString(),
  );
  late final _user = TextEditingController(text: widget.host?.user);
  late final _group = TextEditingController(text: widget.host?.group);
  final _form = GlobalKey<FormState>();
  bool _busy = false;

  @override
  void dispose() {
    for (final c in [_name, _address, _port, _user, _group]) {
      c.dispose();
    }
    super.dispose();
  }

  Future<void> _save() async {
    if (!_form.currentState!.validate()) return;
    final old = widget.host;
    final host = _address.text.trim();
    final port = int.parse(_port.text);
    final user = _user.text.trim();
    final changed =
        old != null &&
        (old.host != host || old.port != port || old.user != user);
    if (changed &&
        !await confirm(
          context,
          context.tr('Change SSH destination?', 'Сменить адрес SSH?'),
          context.tr(
            'This clears the saved login secret and trusted host key for this profile.',
            'Пароль или приватный ключ и отпечаток сервера для этого профиля будут сброшены.',
          ),
          context.tr('Change', 'Изменить'),
          destructive: true,
        ))
      return;
    if (!mounted) return;
    setState(() => _busy = true);
    try {
      final profile = Host(
        id: old?.id ?? widget.library.newId(),
        name: _name.text.trim().isEmpty
            ? host.substring(0, host.length.clamp(0, 80))
            : _name.text.trim(),
        host: host,
        user: user,
        port: port,
        group: _group.text.trim(),
        fingerprint: changed ? null : old?.fingerprint,
      );
      final secret = old == null || changed
          ? const Credentials()
          : await widget.library.credentials(old.id);
      if (old != null && !widget.library.hosts.contains(old)) {
        throw const LibraryError('staleEditor');
      }
      await widget.library.save(profile, secret, expected: old);
      if (mounted) Navigator.pop(context, profile);
    } catch (e) {
      if (!mounted) return;
      setState(() => _busy = false);
      context.notify(context.error(e));
    }
  }

  @override
  Widget build(BuildContext context) {
    final t = context.tr;
    final groups = widget.library.hosts
        .map((h) => h.group)
        .where((g) => g.isNotEmpty)
        .toSet();
    String? requiredValue(String? v) =>
        v == null ||
            v.trim().isEmpty ||
            RegExp(r'\s|[\x00-\x1f]').hasMatch(v.trim())
        ? t('Required, no spaces', 'Заполните без пробелов')
        : null;
    Widget field(
      String label,
      TextEditingController ctrl, {
      String? Function(String?)? check,
      bool port = false,
    }) => Padding(
      padding: const EdgeInsets.only(bottom: 12),
      child: TextFormField(
        controller: ctrl,
        decoration: InputDecoration(labelText: label),
        autocorrect: false,
        enableSuggestions: false,
        textInputAction: TextInputAction.next,
        keyboardType: port ? TextInputType.number : TextInputType.text,
        inputFormatters: [
          if (port) FilteringTextInputFormatter.digitsOnly,
          LengthLimitingTextInputFormatter(
            port
                ? 5
                : ctrl == _name
                ? 80
                : ctrl == _user
                ? 128
                : ctrl == _group
                ? 256
                : 253,
          ),
        ],
        validator: check,
      ),
    );
    return Scaffold(
      appBar: AppBar(
        title: Text(
          widget.host == null
              ? t('New server', 'Новый сервер')
              : t('Edit server', 'Изменить сервер'),
        ),
      ),
      body: SafeArea(
        child: Align(
          alignment: Alignment.topCenter,
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 560),
            child: Form(
              key: _form,
              child: ListView(
                padding: const EdgeInsets.all(18),
                children: [
                  field(t('Name (optional)', 'Имя (необязательно)'), _name),
                  field(
                    t('Host or IP', 'Хост или IP'),
                    _address,
                    check: (s) =>
                        requiredValue(s) ??
                        (RegExp(r'^[a-zA-Z0-9.::_-]+$').hasMatch(s!.trim())
                            ? null
                            : t(
                                'Check the host name or IP.',
                                'Проверьте имя хоста или IP.',
                              )),
                  ),
                  field(
                    t('Port', 'Порт'),
                    _port,
                    port: true,
                    check: (s) {
                      final n = int.tryParse(s ?? '') ?? 0;
                      return n < 1 || n > 65535 ? '1–65535' : null;
                    },
                  ),
                  field(
                    t('Username', 'Пользователь'),
                    _user,
                    check: requiredValue,
                  ),
                  field(t('Group', 'Группа'), _group),
                  if (groups.isNotEmpty)
                    Wrap(
                      spacing: 6,
                      children: [
                        for (final g in groups)
                          ActionChip(
                            label: Text(g),
                            onPressed: () => _group.text = g,
                          ),
                      ],
                    ),
                  const SizedBox(height: 12),
                  Text(
                    t(
                      'Enter your password or private key when connecting. Saved logins may sync when credential sharing is enabled.',
                      'Введите пароль или приватный ключ при подключении. Сохранённые данные входа могут синхронизироваться, если включена их передача.',
                    ),
                  ),
                  const SizedBox(height: 16),
                  FilledButton.icon(
                    onPressed: _busy ? null : _save,
                    icon: const Icon(Icons.check),
                    label: Text(t('Save', 'Сохранить')),
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}

class LoginPrompt extends StatefulWidget {
  const LoginPrompt(
    this.host, {
    super.key,
    this.storedKey,
    this.synced = false,
  });
  final Host host;
  final Credentials? storedKey;
  final bool synced;

  @override
  State<LoginPrompt> createState() => _LoginPromptState();
}

class _LoginPromptState extends State<LoginPrompt> {
  final _password = TextEditingController();
  String _privateKey = '';
  bool _key = false;
  bool _remember = false;
  String? _error;

  @override
  void initState() {
    super.initState();
    if (widget.storedKey != null) {
      _privateKey = widget.storedKey!.privateKey;
      _key = true;
    }
  }

  @override
  void dispose() {
    _password.dispose();
    _privateKey = '';
    super.dispose();
  }

  Future<void> _readKey(bool fromClipboard) async {
    const limit = 128 * 1024;
    try {
      String pem;
      if (fromClipboard) {
        pem = (await Clipboard.getData(Clipboard.kTextPlain))?.text ?? '';
      } else {
        final selected = await usingPicker<String?>(() async {
          final files = await FilePicker.pickFiles();
          if (files.isEmpty) return null;
          final data = BytesBuilder(copy: false);
          await for (final chunk in files.single.readAsByteStream()) {
            if (data.length + chunk.length > limit)
              throw const FormatException();
            data.add(chunk);
          }
          final bytes = data.takeBytes();
          try {
            return utf8.decode(bytes);
          } finally {
            bytes.fillRange(0, bytes.length, 0);
          }
        });
        if (selected == null) return;
        pem = selected;
      }
      if (pem.length > limit ||
          !pem.trimLeft().startsWith('-----BEGIN ') ||
          !pem.contains('PRIVATE KEY-----')) {
        throw const FormatException();
      }
      if (mounted && _key)
        setState(() {
          _privateKey = pem.trim() + '\n';
          _error = null;
        });
    } catch (_) {
      if (mounted)
        setState(() {
          _privateKey = '';
          _error = context.tr(
            'Choose an OpenSSH or PEM key.',
            'Выберите ключ OpenSSH или PEM.',
          );
        });
    }
  }

  void _connect() {
    if ((_key && _privateKey.isEmpty) || (!_key && _password.text.isEmpty)) {
      setState(
        () => _error = context.tr(
          'Enter a credential.',
          'Укажите данные для входа.',
        ),
      );
      return;
    }
    final auth = _key
        ? Credentials(
            privateKey: _privateKey,
            passphrase: _password.text,
            password: widget.storedKey?.password ?? '',
          )
        : Credentials(password: _password.text);
    Navigator.pop(context, (auth, _remember));
  }

  @override
  Widget build(BuildContext context) {
    final t = context.tr;
    return AlertDialog(
      scrollable: true,
      title: Text(t('SSH login', 'Вход по SSH')),
      content: SizedBox(
        width: 390,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Text(address(widget.host)),
            const SizedBox(height: 12),
            if (widget.storedKey == null)
              SegmentedButton<bool>(
                segments: [
                  ButtonSegment(
                    value: false,
                    label: Text(t('Password', 'Пароль')),
                  ),
                  ButtonSegment(value: true, label: Text(t('Key', 'Ключ'))),
                ],
                selected: {_key},
                onSelectionChanged: (choice) => setState(() {
                  _key = choice.single;
                  _password.clear();
                  _privateKey = '';
                  _error = null;
                }),
              ),
            const SizedBox(height: 12),
            if (_key) ...[
              if (_privateKey.isNotEmpty)
                Text(t('Private key loaded', 'Приватный ключ загружен')),
              if (widget.storedKey == null)
                Wrap(
                  spacing: 8,
                  children: [
                    OutlinedButton(
                      onPressed: () => _readKey(false),
                      child: Text(t('Open key file', 'Файл ключа')),
                    ),
                    OutlinedButton(
                      onPressed: () => _readKey(true),
                      child: Text(t('Paste key', 'Вставить ключ')),
                    ),
                  ],
                ),
              const SizedBox(height: 12),
            ],
            TextField(
              controller: _password,
              obscureText: true,
              autocorrect: false,
              enableSuggestions: false,
              enableIMEPersonalizedLearning: false,
              onSubmitted: (_) => _connect(),
              decoration: InputDecoration(
                errorText: _error,
                labelText: _key
                    ? t('Passphrase (optional)', 'Пароль ключа (необязательно)')
                    : t('Password', 'Пароль'),
              ),
            ),
            CheckboxListTile(
              contentPadding: EdgeInsets.zero,
              value: _remember,
              title: Text(
                widget.synced
                    ? t(
                        'Save and sync login',
                        'Сохранить и синхронизировать данные входа',
                      )
                    : t('Remember on this device', 'Запомнить на устройстве'),
              ),
              onChanged: (v) => setState(() => _remember = v ?? false),
            ),
          ],
        ),
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.pop(context),
          child: Text(t('Cancel', 'Отмена')),
        ),
        FilledButton(
          onPressed: _connect,
          child: Text(t('Connect', 'Подключить')),
        ),
      ],
    );
  }
}
