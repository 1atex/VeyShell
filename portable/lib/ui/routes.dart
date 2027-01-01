import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../library.dart';
import '../models.dart';
import '../routes.dart';
import '../ssh.dart';
import 'editor.dart';
import 'style.dart';

class RoutePage extends StatefulWidget {
  const RoutePage({super.key, required this.book, required this.host});
  final HostLibrary book;
  final Host host;

  @override
  State<RoutePage> createState() => _RoutePageState();
}

class _RoutePageState extends State<RoutePage> {
  late final initial = widget.book.routeFor(widget.host);
  late RouteKind mode = initial.kind == RouteKind.stale
      ? RouteKind.direct
      : initial.kind;
  late final candidates = widget.book.hosts
      .where((h) => h.id != widget.host.id && h.fingerprint != null)
      .toList();
  late Host? selected = candidates.where(initial.matches).firstOrNull;
  bool get proxy => mode == RouteKind.socks5 || mode == RouteKind.http;
  late final proxyHost = TextEditingController(text: proxy ? initial.host : '');
  late final port = TextEditingController(
    text: proxy ? initial.port.toString() : '',
  );
  late final user = TextEditingController(text: proxy ? initial.user : '');
  final password = TextEditingController();
  late bool keep = initial.password.isNotEmpty;
  bool busy = false;

  @override
  void dispose() {
    for (final c in [proxyHost, port, user, password]) {
      c.dispose();
    }
    super.dispose();
  }

  void changeProxy(String _) {
    if (keep) setState(() => keep = false);
  }

  Future<void> save() async {
    if (busy) return;
    final t = context.tr;
    if (mode == RouteKind.jump && selected == null) {
      context.notify(
        t('Choose a trusted server.', 'Выберите доверенный сервер.'),
      );
      return;
    }
    final route = switch (mode) {
      RouteKind.direct => RouteSpec.direct,
      RouteKind.jump => RouteSpec.jump(selected!),
      _ => RouteSpec(
        mode,
        host: proxyHost.text.trim(),
        port: int.tryParse(port.text) ?? 0,
        user: user.text.trim(),
        password: keep ? initial.password : password.text,
      ),
    };
    if (!route.valid) {
      context.notify(
        t(
          'Check the proxy address, port and both login fields.',
          'Проверьте адрес и порт прокси. Заполните оба поля входа или оставьте их пустыми.',
        ),
      );
      return;
    }
    setState(() => busy = true);
    try {
      if (route.kind == RouteKind.direct && initial.kind != RouteKind.direct) {
        final ok = await confirm(
          context,
          t('Connect directly?', 'Подключаться напрямую?'),
          address(widget.host) +
              '\n\n' +
              t(
                'This removes the route and any saved proxy login on this device.',
                'Маршрут и сохранённые данные входа прокси на этом устройстве будут удалены.',
              ),
          t('Remove route', 'Убрать маршрут'),
          destructive: true,
        );
        if (!mounted || !ok) return;
      }
      await widget.book.saveRoute(widget.host, route, expected: initial);
      if (mounted) Navigator.pop(context);
    } catch (e) {
      if (!mounted) return;
      context.notify(switch (e is LibraryError ? e.code : '') {
        'routeLoop' => t(
          'Remove the loop or use at most five jump hosts.',
          'Уберите цикл или оставьте не более пяти промежуточных серверов.',
        ),
        'jumpLogin' => t(
          'First save a login on each jump host.',
          'Сначала сохраните данные входа на каждом промежуточном сервере.',
        ),
        'route' => t(
          'Check the route and trusted keys on your jump hosts.',
          'Проверьте маршрут и доверенные ключи промежуточных серверов.',
        ),
        _ => context.error(e),
      });
    } finally {
      if (mounted) setState(() => busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final t = context.tr;
    return _NetworkPage(
      title: t('SSH route', 'Маршрут SSH'),
      host: widget.host,
      busy: busy,
      children: [
        if (initial.kind == RouteKind.stale ||
            (initial.kind == RouteKind.jump &&
                !candidates.any(initial.matches)))
          _Note(
            t(
              'The saved route cannot be used. Choose a new route to continue.',
              'Сохранённый маршрут недоступен. Чтобы подключиться, выберите новый маршрут.',
            ),
            warning: true,
          ),
        _Choices<RouteKind>(
          labels: {
            RouteKind.direct: t('Direct', 'Напрямую'),
            RouteKind.jump: 'ProxyJump',
            RouteKind.socks5: 'SOCKS5',
            RouteKind.http: 'HTTP CONNECT',
          },
          value: mode,
          onChanged: (value) {
            if (value == mode) return;
            // Never carry credentials from a saved proxy to a different proxy.
            proxyHost.clear();
            port.text = value == RouteKind.http ? '8080' : '1080';
            user.clear();
            password.clear();
            setState(() {
              keep = false;
              mode = value;
            });
          },
        ),
        if (mode == RouteKind.jump) ...[
          _Note(
            t(
              'Use a saved server with a verified host key and a saved login. Its own route is used first.',
              'Выберите сервер с проверенным отпечатком и сохранёнными данными входа. Учитывается и его собственный маршрут.',
            ),
          ),
          if (candidates.isEmpty)
            Text(
              t(
                'Connect to a jump host over SSH first.',
                'Сначала подключитесь к промежуточному серверу по SSH.',
              ),
            )
          else
            DropdownButtonFormField<Host>(
              isExpanded: true,
              initialValue: selected,
              decoration: InputDecoration(
                labelText: t('Jump host', 'Промежуточный сервер'),
              ),
              items: [
                for (final host in candidates)
                  DropdownMenuItem(
                    value: host,
                    child: Text(
                      host.name + ' · ' + address(host),
                      overflow: TextOverflow.ellipsis,
                    ),
                  ),
              ],
              onChanged: (v) => setState(() => selected = v),
            ),
          if (selected != null) SelectableText(address(selected!)),
        ],
        if (proxy) ...[
          _Entry(
            proxyHost,
            t('Proxy host or IP', 'Адрес прокси'),
            onChanged: changeProxy,
          ),
          _Entry(
            port,
            t('Proxy port', 'Порт прокси'),
            number: true,
            onChanged: changeProxy,
          ),
          _Entry(
            user,
            t('Username (optional)', 'Логин (необязательно)'),
            onChanged: changeProxy,
          ),
          _Entry(
            password,
            keep
                ? t('Password saved', 'Пароль сохранён')
                : t('Password', 'Пароль'),
            secret: true,
            onChanged: changeProxy,
          ),
          _Note(
            t(
              'The proxy sees the destination. Proxy logins are sent without TLS. Use only a trusted network.',
              'Прокси видит адрес назначения. Данные входа в прокси передаются без TLS. Используйте доверенную сеть.',
            ),
            warning: true,
          ),
        ],
        _Note(
          t(
            'Stored on this device only. Applies to the next SSH or SFTP connection. A failed route never falls back to direct.',
            'Только на этом устройстве. Изменения вступят в силу при следующем подключении SSH или SFTP. При ошибке маршрута прямого подключения не будет.',
          ),
        ),
        FilledButton.icon(
          onPressed: busy ? null : save,
          icon: const Icon(Icons.check),
          label: Text(t('Save route', 'Сохранить маршрут')),
        ),
      ],
    );
  }
}

class TunnelsPage extends StatefulWidget {
  const TunnelsPage({super.key, required this.session, required this.host});
  final SshSession session;
  final Host host;
  @override
  State<TunnelsPage> createState() => _TunnelsPageState();
}

class _TunnelsPageState extends State<TunnelsPage> {
  TunnelKind mode = TunnelKind.local;
  final port = TextEditingController();
  final dest = TextEditingController(text: '127.0.0.1');
  final target = TextEditingController();
  bool busy = false;
  bool get remote => mode == TunnelKind.remote;
  bool get socks => mode == TunnelKind.dynamic;

  @override
  void initState() {
    super.initState();
    widget.session.done.then((_) {
      if (mounted) setState(() {});
    });
  }

  @override
  void dispose() {
    for (final c in [port, dest, target]) {
      c.dispose();
    }
    super.dispose();
  }

  Future<void> open() async {
    final t = context.tr;
    final bind = int.tryParse(port.text) ?? 0;
    final host = dest.text.trim();
    final to = int.tryParse(target.text) ?? 0;
    if (!routePortValid(bind) ||
        (!socks && (!routeHostValid(host) || !routePortValid(to)))) {
      context.notify(
        t(
          'Check the address and ports (1–65535).',
          'Проверьте адрес и порты (1–65535).',
        ),
      );
      return;
    }
    setState(() => busy = true);
    try {
      final ok = await confirm(
        context,
        t('Start tunnel?', 'Открыть туннель?'),
        address(widget.host) +
            '\n\n' +
            _path(mode, bind, host, to) +
            '\n\n' +
            _scope(mode),
        t('Start', 'Открыть'),
      );
      if (!mounted || !ok || !widget.session.connected) return;
      final tunnel = await widget.session.startTunnel(mode, bind, host, to);
      if (!mounted) {
        await tunnel.handle.close();
        return;
      }
      tunnel.handle.done.whenComplete(() {
        if (mounted) setState(() {});
      }).ignore();
      port.clear();
    } catch (_) {
      if (mounted)
        context.notify(
          t(
            'Tunnel failed. Check forwarding permissions and the listening port.',
            'Не удалось открыть туннель. Проверьте разрешение на проброс и свободен ли порт.',
          ),
        );
    } finally {
      if (mounted) setState(() => busy = false);
    }
  }

  String _scope(TunnelKind kind) {
    final t = context.tr;
    return switch (kind) {
      TunnelKind.local => t(
        'Apps on this device can reach the destination through this SSH server.',
        'Приложения на этом устройстве получат доступ к назначению через SSH-сервер.',
      ),
      TunnelKind.remote => t(
        'The server can reach a service from this device. The server may override the loopback binding and expose the port externally.',
        'Сервер получит доступ к сервису через это устройство. Настройки сервера могут открыть порт для внешних подключений даже при запросе 127.0.0.1.',
      ),
      TunnelKind.dynamic => t(
        'Apps on this device can use SOCKS5 without a password through the SSH server.',
        'Приложения на устройстве смогут использовать SOCKS5 без пароля через SSH-сервер.',
      ),
    };
  }

  String _path(TunnelKind kind, int bind, String host, int to) {
    final t = context.tr;
    final device = t('Device', 'Устройство');
    final server = t('Server', 'Сервер');
    final local = routeAddress('127.0.0.1', bind);
    return switch (kind) {
      TunnelKind.local => '$device $local\n→ $server ' + routeAddress(host, to),
      TunnelKind.remote =>
        '$server $local\n→ $device ' + routeAddress(host, to),
      TunnelKind.dynamic => 'SOCKS5 · $device $local',
    };
  }

  Future<void> stop(ActiveTunnel tunnel) async {
    final t = context.tr;
    setState(() => busy = true);
    try {
      if (!await confirm(
            context,
            t('Stop tunnel?', 'Закрыть туннель?'),
            address(widget.host) +
                '\n\n' +
                _path(
                  tunnel.kind,
                  tunnel.handle.port,
                  tunnel.host,
                  tunnel.target,
                ),
            t('Stop', 'Закрыть'),
            destructive: true,
          ) ||
          !mounted)
        return;
      await tunnel.handle.close().timeout(const Duration(seconds: 15));
    } catch (_) {
      if (mounted)
        context.notify(
          t(
            'Check the tunnel status or disconnect SSH.',
            'Проверьте состояние туннеля или отключите SSH.',
          ),
        );
    } finally {
      if (mounted) setState(() => busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final t = context.tr;
    final openTunnels = widget.session.tunnels;
    return _NetworkPage(
      title: t('SSH tunnels', 'SSH-туннели'),
      host: widget.host,
      busy: busy,
      children: [
        if (!widget.session.connected)
          _Note(
            t(
              'SSH disconnected. All tunnels are closed.',
              'SSH отключён. Все туннели закрыты.',
            ),
            warning: true,
          )
        else ...[
          if (openTunnels.isNotEmpty)
            Panel(
              padding: 10,
              child: Column(
                children: [
                  for (final tunnel in openTunnels)
                    ListTile(
                      contentPadding: const EdgeInsets.only(left: 4),
                      title: SelectableText(
                        _path(
                          tunnel.kind,
                          tunnel.handle.port,
                          tunnel.host,
                          tunnel.target,
                        ),
                        style: Theme.of(context).textTheme.bodyMedium,
                      ),
                      trailing: IconButton(
                        icon: const Icon(Icons.stop_circle_outlined),
                        tooltip: t('Stop', 'Закрыть'),
                        onPressed: () => stop(tunnel),
                      ),
                    ),
                ],
              ),
            ),
          _Choices<TunnelKind>(
            labels: {
              TunnelKind.local: t('Local', 'Локальный'),
              TunnelKind.remote: t('Remote', 'Обратный'),
              TunnelKind.dynamic: 'SOCKS5',
            },
            value: mode,
            onChanged: (v) => setState(() => mode = v),
          ),
          _Entry(
            port,
            remote
                ? t('Listen port on server', 'Порт на сервере')
                : t('Listen port on device', 'Порт на устройстве'),
            number: true,
          ),
          if (!socks) ...[
            _Entry(
              dest,
              remote
                  ? t('Target from device', 'Адрес со стороны устройства')
                  : t('Target from server', 'Адрес со стороны сервера'),
            ),
            _Entry(
              target,
              t('Destination port', 'Порт назначения'),
              number: true,
            ),
          ],
          _Note(_scope(mode), warning: remote || socks),
          FilledButton.icon(
            onPressed: busy ? null : open,
            icon: const Icon(Icons.add),
            label: Text(t('Start tunnel', 'Открыть туннель')),
          ),
          Text(
            t(
              'Tunnels close with the SSH session. They never restart automatically.',
              'Туннели закрываются вместе с сеансом SSH. Автоматического перезапуска нет.',
            ),
            style: Theme.of(context).textTheme.bodySmall,
          ),
        ],
      ],
    );
  }
}

class _NetworkPage extends StatelessWidget {
  const _NetworkPage({
    required this.title,
    required this.host,
    required this.busy,
    required this.children,
  });
  final String title;
  final Host host;
  final bool busy;
  final List<Widget> children;
  @override
  Widget build(BuildContext context) => Scaffold(
    appBar: AppBar(title: Text(title)),
    body: SafeArea(
      child: Align(
        alignment: Alignment.topCenter,
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 580),
          child: AbsorbPointer(
            absorbing: busy,
            child: ListView(
              keyboardDismissBehavior: ScrollViewKeyboardDismissBehavior.onDrag,
              padding: const EdgeInsets.all(16),
              children: [
                Text(host.name, style: Theme.of(context).textTheme.titleLarge),
                SelectableText(
                  address(host),
                  style: Theme.of(context).textTheme.bodyMedium?.copyWith(
                    color: context.colors.primary,
                  ),
                ),
                if (busy) const LinearProgressIndicator(),
                for (final child in children)
                  Padding(
                    padding: const EdgeInsets.only(top: 16),
                    child: child,
                  ),
              ],
            ),
          ),
        ),
      ),
    ),
  );
}

class _Choices<T> extends StatelessWidget {
  const _Choices({
    required this.labels,
    required this.value,
    required this.onChanged,
  });
  final Map<T, String> labels;
  final T value;
  final ValueChanged<T> onChanged;
  @override
  Widget build(BuildContext context) => Wrap(
    spacing: 8,
    runSpacing: 4,
    children: [
      for (final e in labels.entries)
        ChoiceChip(
          label: Text(e.value),
          selected: e.key == value,
          onSelected: (_) => onChanged(e.key),
        ),
    ],
  );
}

class _Entry extends StatelessWidget {
  const _Entry(
    this.controller,
    this.label, {
    this.number = false,
    this.secret = false,
    this.onChanged,
  });
  final TextEditingController controller;
  final String label;
  final bool number, secret;
  final ValueChanged<String>? onChanged;
  @override
  Widget build(BuildContext context) => TextField(
    controller: controller,
    obscureText: secret,
    autocorrect: false,
    enableSuggestions: false,
    enableIMEPersonalizedLearning: false,
    keyboardType: number
        ? TextInputType.number
        : secret
        ? TextInputType.visiblePassword
        : TextInputType.text,
    inputFormatters: number
        ? [
            FilteringTextInputFormatter.digitsOnly,
            LengthLimitingTextInputFormatter(5),
          ]
        : null,
    onChanged: onChanged,
    decoration: InputDecoration(
      labelText: label,
      border: const OutlineInputBorder(),
    ),
  );
}

class _Note extends StatelessWidget {
  const _Note(this.text, {this.warning = false});
  final String text;
  final bool warning;
  @override
  Widget build(BuildContext context) => Row(
    crossAxisAlignment: CrossAxisAlignment.start,
    children: [
      Icon(
        warning ? Icons.warning_amber : Icons.info_outline,
        size: 20,
        color: warning ? context.colors.error : context.colors.primary,
      ),
      const SizedBox(width: 10),
      Expanded(child: Text(text, style: Theme.of(context).textTheme.bodySmall)),
    ],
  );
}
