import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'package:dartssh2/dartssh2.dart' show SSHKeyPair;

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_localizations/flutter_localizations.dart';

import 'google.dart';
import 'library.dart';
import 'models.dart';
import 'picker.dart';
import 'ssh.dart';
import 'transfer.dart';
import 'ui/monitor.dart';
import 'ui/routes.dart';
import 'ui/operations.dart';
import 'ui/appearance.dart';
import 'ui/disconnected.dart';
import 'ui/editor.dart';
import 'ui/servers.dart';
import 'ui/style.dart';
import 'ui/sync.dart';
import 'ui/workspace.dart';
import 'vault.dart' show parseSetup, recoveryHost;

part 'apple.dart';

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  // Recover from a previous interruption while selecting a key or file.
  try {
    await cleanPickerCache().timeout(const Duration(seconds: 3));
  } catch (_) {
    // The per-operation cleanup runs again at the end of each selection.
  }
  if (Platform.isIOS || Platform.isAndroid) {
    try {
      await prepareTransferCache();
    } catch (_) {
      // The first download retries cache initialization.
    }
  }
  runApp(VeyShell(library: HostLibrary()));
}

class VeyShell extends StatefulWidget {
  const VeyShell({
    required this.library,
    this.newSession = SshSession.new,
    super.key,
  });
  final HostLibrary library;
  final SshSession Function() newSession;
  @override
  State<VeyShell> createState() => _VeyShellState();
}

class _VeyShellState extends State<VeyShell> with WidgetsBindingObserver {
  Locale? _locale;
  ThemeMode _mode = ThemeMode.dark;
  DisplayOptions _options = (
    compact: false,
    terminalFont: 14,
    terminalPalette: 'match',
  );
  bool _hidden = false;
  String _palette = 'mint';

  void _updateColors() {
    final book = widget.library;
    final lang = book.russian;
    final locale = lang == null ? null : Locale(lang ? 'ru' : 'en');
    final mode = ThemeMode.values.byName(book.appearance);
    final options = (
      compact: book.compact,
      terminalFont: book.terminalFont,
      terminalPalette: book.terminalPalette,
    );
    if (_palette != book.palette ||
        _mode != mode ||
        _options != options ||
        _locale != locale) {
      setState(() {
        _palette = book.palette;
        _mode = mode;
        _options = options;
        _locale = locale;
      });
    }
  }

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    _updateColors();
    widget.library.addListener(_updateColors);
    widget.library.watch(true);
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    widget.library.removeListener(_updateColors);
    widget.library.watch(false);
    super.dispose();
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    final hide =
        state == AppLifecycleState.hidden ||
        state == AppLifecycleState.paused ||
        (state == AppLifecycleState.inactive &&
            (Platform.isIOS || Platform.isAndroid));
    if (hide != _hidden) setState(() => _hidden = hide);
    widget.library.watch(!hide);
  }

  @override
  Widget build(BuildContext context) => MaterialApp(
    title: 'VeyShell',
    debugShowCheckedModeBanner: false,
    localizationsDelegates: GlobalMaterialLocalizations.delegates,
    supportedLocales: const [Locale('en'), Locale('ru')],
    locale: _locale,
    theme: veyTheme(false, _palette),
    darkTheme: veyTheme(true, _palette),
    themeMode: _mode,
    builder: (context, child) => Stack(
      fit: StackFit.expand,
      children: [
        DisplayScope(options: _options, child: child!),
        if (_hidden) ColoredBox(color: context.colors.surface),
      ],
    ),
    home: _Home(widget.library, widget.newSession),
  );
}

class _Home extends StatefulWidget {
  const _Home(this.book, this.newSession);
  final HostLibrary book;
  final SshSession Function() newSession;

  @override
  State<_Home> createState() => _HomeState();
}

class _HomeState extends State<_Home> {
  HostLibrary get book => widget.book;
  final sessions = <String, (Host, SshSession)>{};
  SshSession? connecting;
  String? active;
  final fileTabs = <String>{};
  final reconnectErrors = <String, Object>{};
  bool _offline(String id) => sessions[id]?.$2.connected == false;
  int page = 0;
  bool loading = true;
  Object? failure;
  String? _lastHome, _notice;
  bool? _nativeSync;
  bool _toolOpen = false;
  final _opening = <SshSession>{};

  Future<void> _openPage(Widget child) async {
    if (_toolOpen || connecting != null || !mounted) return;
    FocusManager.instance.primaryFocus?.unfocus();
    setState(() => _toolOpen = true);
    try {
      await Navigator.of(
        context,
      ).push(MaterialPageRoute<void>(builder: (_) => child));
    } finally {
      if (mounted) setState(() => _toolOpen = false);
    }
  }

  void _route(Host host) {
    if (book.hosts.contains(host))
      unawaited(_openPage(RoutePage(book: book, host: host)));
  }

  void _tool(String action, (Host, SshSession) pair) {
    final (host, session) = pair;
    if (!session.connected ||
        session.fileOnly ||
        sessions[host.id]?.$2 != session)
      return;
    final screen = switch (action) {
      'monitor' => MonitorPage(host: host, session: session),
      'tunnels' => TunnelsPage(host: host, session: session),
      _ => OperationsPage(
        host: host,
        session: session,
        agent: action == 'agent',
        targets: () => [
          for (final p in sessions.values)
            if (p.$2.connected && !p.$2.fileOnly) p,
        ],
      ),
    };
    unawaited(_openPage(screen));
  }

  Future<void> _shell(Host host, SshSession session) async {
    if (!_opening.add(session)) return;
    setState(() {});
    try {
      await session.openShell();
      if (!mounted ||
          sessions[host.id]?.$2 != session ||
          session.fileOnly ||
          !session.connected)
        return;
      if (active == host.id && page == 1) _show(host.id, false);
    } catch (e) {
      if (mounted && active == host.id && sessions[host.id]?.$2 == session) {
        context.notify(context.error(e));
      }
    } finally {
      if (mounted) setState(() => _opening.remove(session));
    }
  }

  @override
  void initState() {
    super.initState();
    book.addListener(_changed);
    if (Platform.isIOS) googleAccount.addListener(_changed);
    if (Platform.isIOS) _channel.setMethodCallHandler(_handleHome);
    _load();
  }

  Future<void> _load() async {
    setState(() {
      loading = true;
      failure = null;
    });
    try {
      await book.load();
    } catch (e) {
      failure = e;
    } finally {
      if (mounted) setState(() => loading = false);
    }
  }

  void _changed() {
    final latest = {for (final h in book.hosts) h.id: h};
    for (final entry in sessions.values.toList()) {
      final old = entry.$1;
      final h = latest[old.id];
      if (h == null || !h.sameEndpoint(old)) {
        _drop(old.id);
      } else {
        sessions[old.id] = (h, entry.$2);
      }
    }
    setState(() {});
  }

  @override
  void dispose() {
    book.removeListener(_changed);
    if (Platform.isIOS) googleAccount.removeListener(_changed);
    if (Platform.isIOS) _channel.setMethodCallHandler(null);
    connecting?.close();
    for (final pair in sessions.values) {
      pair.$2.close();
    }
    super.dispose();
  }

  void _drop(String id) {
    sessions.remove(id)?.$2.close();
    fileTabs.remove(id);
    reconnectErrors.remove(id);
    if (active == id) {
      active = sessions.keys.firstOrNull;
      // Do not silently redirect keyboard input to another host.
      if (page == 1) page = 0;
    }
  }

  void _show(String id, bool sftp) {
    setState(() {
      active = id;
      if (sftp) {
        fileTabs.add(id);
      } else {
        fileTabs.remove(id);
      }
      page = 1;
    });
  }

  Future<void> _connect(Host host, bool sftp) async {
    if (connecting != null) return;
    if (!book.hosts.contains(host)) {
      context.notify(context.error(const LibraryError('staleEditor')));
      return;
    }
    if (sessions.containsKey(host.id) && !_offline(host.id)) {
      final session = sessions[host.id]!.$2;
      if (!sftp && session.fileOnly) {
        _show(host.id, true);
        await _shell(host, session);
        return;
      }
      _show(host.id, sftp);
      return;
    }
    final session = widget.newSession()
      ..routes = book
      ..allowFileOnly = sftp;
    session.onShellClosed = () {
      if (mounted && sessions[host.id]?.$2 == session)
        setState(() => fileTabs.add(host.id));
    };
    setState(() {
      reconnectErrors.remove(host.id);
      connecting = session;
    });
    bool current() =>
        mounted &&
        session == connecting &&
        book.hosts.any((h) => h.id == host.id && h.sameEndpoint(host));
    try {
      var credentials = await book.credentials(host.id);
      if (!current()) return;
      var remember = false;
      final needsPhrase =
          credentials.privateKey.isNotEmpty &&
          credentials.passphrase.isEmpty &&
          SSHKeyPair.isEncryptedPem(credentials.privateKey);
      if (credentials.empty || needsPhrase) {
        final response = await showDialog<(Credentials, bool)>(
          context: context,
          builder: (_) => LoginPrompt(
            host,
            synced: book.syncSecrets,
            storedKey: needsPhrase ? credentials : null,
          ),
        );
        if (response == null || !current()) return;
        credentials = response.$1;
        remember = response.$2;
      }
      await session.connect(
        host,
        credentials,
        confirmHostKey: (fingerprint) async {
          if (!current()) return false;
          final trusted = await confirm(
            context,
            context.tr('Trust this host?', 'Доверять серверу?'),
            '${address(host)}\n\n$fingerprint\n\n${context.tr("Check this fingerprint with the server owner before connecting.", "Сверьте отпечаток с владельцем сервера до подключения.")}',
            context.tr('Trust', 'Доверять'),
          );
          if (!trusted || !current()) return false;
          // Fail closed on local keyring errors, before sending credentials.
          await book.pin(host.id, fingerprint);
          return current();
        },
      );
      if (!current()) return;
      if (remember)
        await book.save(
          book.hosts.firstWhere((h) => h.id == host.id),
          credentials,
        );
      if (!current()) return;
      // Use the freshly pinned profile on the next connection, even if the
      // first login didn't persist credentials.
      sessions[host.id] = (
        book.hosts.firstWhere((h) => h.id == host.id),
        session,
      );
      _show(host.id, sftp);
      unawaited(
        session.done.then((_) {
          if (!mounted || sessions[host.id]?.$2 != session) return;
          // Keep the old buffer in memory until explicitly closed or replaced.
          setState(() {});
        }),
      );
    } catch (e) {
      if (current()) {
        if (page == 1 && active == host.id && _offline(host.id)) {
          reconnectErrors[host.id] = e;
        } else if (Platform.isIOS && page != 1) {
          _notice = context.error(e);
        } else {
          context.notify(context.error(e));
        }
      }
    } finally {
      if (sessions[host.id]?.$2 != session) session.close();
      if (mounted && connecting == session) setState(() => connecting = null);
    }
  }

  Future<void> _disconnect() async {
    final id = active;
    if (id == null) return;
    final pair = sessions[id]!;
    if (await confirm(
          context,
          context.tr('Disconnect?', 'Отключиться?'),
          '${address(pair.$1)}\n${context.tr("Active transfers will stop.", "Активные передачи прервутся.")}',
          context.tr('Disconnect', 'Отключить'),
        ) &&
        mounted &&
        sessions[id]?.$2 == pair.$2) {
      setState(() => _drop(id));
    }
  }

  @override
  Widget build(BuildContext context) {
    final t = context.tr;
    final wide = MediaQuery.sizeOf(context).width >= 830;
    final pair = sessions[active];
    final working = page == 1 && pair != null;
    if (Platform.isIOS)
      _updateHome(
        !_toolOpen &&
            !working &&
            connecting == null &&
            !loading &&
            failure == null,
      );
    final labels = [
      t('Servers', 'Серверы'),
      t('Terminal', 'Терминал'),
      t('Sync', 'Синхр.'),
    ];
    const icons = [
      Icons.dns_outlined,
      Icons.terminal,
      Icons.cloud_sync_outlined,
    ];
    void navigate(int n) {
      if (n == 1 && sessions.isEmpty) {
        context.notify(
          t('Connect to a server first.', 'Сначала подключитесь к серверу.'),
        );
        return;
      }
      if (Platform.isIOS && n != 1) _nativeSync = n == 2;
      setState(() => page = n);
    }

    Widget body;
    if (loading) {
      body = const Center(child: CircularProgressIndicator());
    } else if (failure != null) {
      body = Center(
        child: Panel(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              Text(context.error(failure!)),
              FilledButton(
                onPressed: _load,
                child: Text(t('Retry', 'Повторить')),
              ),
            ],
          ),
        ),
      );
    } else if (working && _offline(pair.$1.id)) {
      body = Disconnected(
        error: reconnectErrors[pair.$1.id],
        key: ObjectKey(pair.$2),
        session: pair.$2,
        host: pair.$1,
        reconnect: () => _connect(pair.$1, fileTabs.contains(pair.$1.id)),
        close: () => setState(() => _drop(pair.$1.id)),
      );
    } else if (working) {
      body = Workspace(
        key: ObjectKey(pair.$2),
        session: pair.$2,
        host: pair.$1,
        files: fileTabs.contains(pair.$1.id),
        toggle: () {
          if (pair.$2.fileOnly) {
            unawaited(_shell(pair.$1, pair.$2));
          } else {
            _show(pair.$1.id, !fileTabs.contains(pair.$1.id));
          }
        },
        opening: _opening.contains(pair.$2),
        tool: (action) => _tool(action, pair),
        disconnect: _disconnect,
      );
    } else if (Platform.isIOS) {
      body = const Center(child: CircularProgressIndicator());
    } else if (page == 2) {
      body = SyncPage(book);
    } else {
      body = Servers(
        book,
        connected: sessions.keys.where((id) => !_offline(id)).toSet(),
        offline: sessions.keys.where(_offline).toSet(),
        review: (host) {
          if (_offline(host.id) && book.hosts.contains(host)) {
            _show(host.id, fileTabs.contains(host.id));
          }
        },
        connect: _connect,
        route: _route,
        sync: () => navigate(2),
      );
    }
    final tabs = ListView(
      scrollDirection: Axis.horizontal,
      children: [
        for (final entry in sessions.entries)
          Padding(
            padding: const EdgeInsets.only(right: 6),
            child: ChoiceChip(
              showCheckmark: false,
              avatar: _offline(entry.key)
                  ? Icon(
                      Icons.link_off,
                      size: 17,
                      semanticLabel: t('Disconnected', 'Отключено'),
                    )
                  : const Icon(Icons.circle, size: 10),
              selected: working && active == entry.key,
              onSelected: (_) => _show(entry.key, fileTabs.contains(entry.key)),
              label: Text(entry.value.$1.name),
            ),
          ),
      ],
    );
    final enabled = connecting == null && !loading && failure == null;
    final compact = working && !wide;
    final keyboard = MediaQuery.viewInsetsOf(context).bottom > 0;
    return PopScope(
      canPop: page == 0 && connecting == null,
      onPopInvokedWithResult: (popped, result) {
        if (popped) return;
        if (connecting != null) {
          setState(() {
            connecting?.close();
            connecting = null;
          });
        } else {
          navigate(0);
        }
      },
      child: Scaffold(
        appBar: compact && keyboard
            ? null
            : AppBar(
                titleSpacing: 12,
                title: Row(
                  children: [
                    if (compact)
                      BackButton(onPressed: () => navigate(0))
                    else ...[
                      const CustomPaint(size: Size(32, 26), painter: Mark()),
                      const SizedBox(width: 8),
                      Flexible(
                        flex: wide ? 0 : 1,
                        child: const Text(
                          'VeyShell',
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: TextStyle(
                            fontSize: 21,
                            fontWeight: FontWeight.w700,
                          ),
                        ),
                      ),
                    ],
                    const SizedBox(width: 14),
                    if (wide || compact)
                      Expanded(child: SizedBox(height: 50, child: tabs)),
                  ],
                ),
                actions: [
                  if (book.linked &&
                      !compact &&
                      (book.syncConflict || book.syncError != null))
                    IconButton(
                      onPressed: () => navigate(2),
                      tooltip: t('Review sync', 'Проверить синхронизацию'),
                      icon: Icon(
                        Icons.cloud_off_outlined,
                        color: context.colors.error,
                      ),
                    ),
                  if (!wide && !compact && sessions.isNotEmpty)
                    IconButton(
                      onPressed: () => navigate(1),
                      icon: Badge.count(
                        count: sessions.length,
                        child: const Icon(Icons.terminal),
                      ),
                      tooltip: labels[1],
                    ),
                  PopupMenuButton<String>(
                    icon: const Icon(Icons.settings_outlined),
                    tooltip: t('Settings', 'Настройки'),
                    itemBuilder: (_) => [
                      for (final (id, icon, label) in [
                        (
                          'appearance',
                          Icons.palette_outlined,
                          t('Appearance', 'Оформление'),
                        ),
                        (
                          'language',
                          Icons.language,
                          context.ru ? 'English' : 'Русский',
                        ),
                        (
                          'sync',
                          Icons.manage_accounts_outlined,
                          t('Account and sync', 'Аккаунт и синхронизация'),
                        ),
                      ])
                        PopupMenuItem(
                          value: id,
                          child: Row(
                            children: [
                              Icon(
                                icon,
                                size: 21,
                                color: context.colors.primary,
                              ),
                              const SizedBox(width: 12),
                              Flexible(child: Text(label)),
                            ],
                          ),
                        ),
                    ],
                    onSelected: (s) async {
                      try {
                        switch (s) {
                          case 'sync':
                            navigate(2);
                          case 'appearance':
                            await Navigator.of(context).push(
                              MaterialPageRoute<void>(
                                builder: (_) => AppearancePage(book),
                              ),
                            );
                          case 'language':
                            await book.theme(
                              book.palette,
                              russian: !context.ru,
                            );
                        }
                      } catch (e) {
                        if (context.mounted) context.notify(context.error(e));
                      }
                    },
                  ),
                ],
              ),
        body: SafeArea(
          child: Row(
            children: [
              if (wide && enabled)
                NavigationRail(
                  backgroundColor: context.colors.surfaceContainerLow,
                  indicatorColor: context.colors.primaryContainer,
                  labelType: NavigationRailLabelType.all,
                  scrollable: true,
                  selectedIndex: page,
                  onDestinationSelected: navigate,
                  destinations: [
                    for (int i = 0; i < 3; i++)
                      NavigationRailDestination(
                        icon: Icon(icons[i]),
                        label: Text(labels[i]),
                      ),
                  ],
                ),
              Expanded(
                child: connecting == null
                    ? body
                    : Center(
                        child: Column(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            const CircularProgressIndicator(),
                            TextButton(
                              onPressed: () => setState(() {
                                connecting?.close();
                                connecting = null;
                              }),
                              child: Text(
                                t('Cancel connection', 'Отменить подключение'),
                              ),
                            ),
                          ],
                        ),
                      ),
              ),
            ],
          ),
        ),
        bottomNavigationBar: wide || !enabled || compact || keyboard
            ? null
            : NavigationBar(
                selectedIndex: page,
                onDestinationSelected: navigate,
                destinations: [
                  for (int i = 0; i < 3; i++)
                    NavigationDestination(
                      icon: Icon(icons[i]),
                      label: labels[i],
                    ),
                ],
              ),
      ),
    );
  }
}
