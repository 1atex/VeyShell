import 'package:flutter/material.dart';
import '../operations.dart';
import '../models.dart';
import '../ssh.dart';
import 'editor.dart';
import 'style.dart';

class OperationsPage extends StatefulWidget {
  const OperationsPage({
    super.key,
    required this.host,
    required this.session,
    required this.targets,
    required this.agent,
  });
  final Host host;
  final SshSession session;
  final Targets targets;
  final bool agent;
  @override
  State<OperationsPage> createState() => _OperationsState();
}

class _OperationsState extends State<OperationsPage> {
  final draft = TextEditingController(), task = TextEditingController();
  final store = SnippetStore();
  final selected = <Target>{};
  final results = <Target, Execution>{};
  final review = GlobalKey();
  final scroll = ScrollController();
  List<String> saved = [];
  Target? desktop;
  late final List<Target> choices;
  bool running = false,
      stopping = false,
      asking = false,
      saving = false,
      available = true;
  String? answer;
  String? submitted;
  @override
  void initState() {
    super.initState();
    choices = List.unmodifiable(widget.targets());
    selected.add((widget.host, widget.session));
    for (final item in choices) {
      item.$2.done.then((_) {
        if (mounted) setState(() {});
      });
    }
    load();
  }

  Future<void> load() async {
    try {
      final commands = await store.read();
      if (mounted) setState(() => saved = commands);
    } catch (_) {
      if (mounted) setState(() => available = false);
    }
  }

  @override
  void dispose() {
    stopping = true;
    draft.dispose();
    task.dispose();
    scroll.dispose();
    super.dispose();
  }

  bool get busy => running || asking;
  Future<void> changeSnippet({String? remove}) async {
    final value = remove ?? draft.text;
    final t = context.tr;
    if (saving || !validCommand(value)) {
      context.notify(
        t(
          'Enter one command per snippet.',
          'Введите одну команду для сниппета.',
        ),
      );
      return;
    }
    if (!await confirm(
          context,
          remove == null
              ? t('Save on this device?', 'Сохранить на устройстве?')
              : t('Remove snippet?', 'Удалить сниппет?'),
          value +
              (remove == null
                  ? t(
                      '\n\nDo not save credentials in commands.',
                      '\n\nНе сохраняйте пароли и ключи в командах.',
                    )
                  : ''),
          remove == null ? t('Save', 'Сохранить') : t('Remove', 'Удалить'),
          destructive: remove != null,
        ) ||
        !mounted)
      return;
    final next = [if (remove == null) value, ...saved.where((s) => s != value)];
    setState(() => saving = true);
    try {
      await store.write(next);
      if (mounted) setState(() => saved = next);
    } catch (e) {
      if (mounted)
        context.notify(
          e is LibraryError
              ? t('Snippet storage is full.', 'Нет места для сниппета.')
              : context.error(e),
        );
    } finally {
      if (mounted) setState(() => saving = false);
    }
  }

  void setDraft(String value) {
    draft.value = TextEditingValue(
      text: value,
      selection: TextSelection.collapsed(offset: value.length),
    );
    if (review.currentContext != null)
      Scrollable.ensureVisible(
        review.currentContext!,
        duration: const Duration(milliseconds: 220),
      );
  }

  Future<void> ask() async {
    final pc = desktop;
    final question = task.text.trim();
    if (pc == null || question.isEmpty || busy || !present(pc, widget.targets))
      return;
    FocusScope.of(context).unfocus();
    final t = context.tr;
    final request = agentRequest(question, context.ru);
    if (!await confirm(
          context,
          t('Send to desktop Codex?', 'Отправить в Codex на ПК?'),
          address(pc.$1) +
              '\n\n' +
              question +
              '\n\n' +
              t(
                'Only this request is sent to the CLI and its model provider. Check for secrets.',
                'В CLI и провайдеру модели уйдёт этот запрос. Проверьте, нет ли секретов.',
              ),
          t('Send', 'Отправить'),
        ) ||
        !mounted ||
        !present(pc, widget.targets))
      return;
    setState(() {
      asking = true;
      answer = null;
    });
    try {
      final reply = await pc.$2.execute(
        agentCommand,
        input: request + '\n',
        timeout: const Duration(minutes: 3),
        limit: 65536,
      );
      if (!mounted) return;
      if (reply.exitCode != 0 ||
          reply.truncated ||
          reply.stdout.trim().isEmpty) {
        throw SshFailure.shell;
      }
      setState(() => answer = reply.stdout.trim());
    } catch (_) {
      if (mounted)
        context.notify(
          t(
            'No complete answer. Check the SSH session, Codex CLI version and login on the PC.',
            'Нет полного ответа. Проверьте соединение, версию Codex CLI и вход на ПК.',
          ),
        );
    } finally {
      if (mounted) setState(() => asking = false);
    }
  }

  Future<void> run() async {
    final t = context.tr;
    final value = draft.text;
    if (!validCommand(value)) {
      context.notify(
        t(
          'Enter a single line without control characters.',
          'Нужна одна строка без управляющих символов.',
        ),
      );
      return;
    }
    final plan = selected.toList(growable: false);
    if (busy || plan.isEmpty || plan.length > 32) return;
    if (plan.any((p) => !present(p, widget.targets))) {
      context.notify(
        t(
          'Deselect disconnected hosts.',
          'Снимите выбор с отключённых серверов.',
        ),
      );
      return;
    }
    FocusScope.of(context).unfocus();
    final details = plan.map((p) => address(p.$1)).join('\n') + '\n\n' + value;
    if (!await confirm(
          context,
          t('Run on selected hosts?', 'Выполнить на выбранных серверах?'),
          details,
          t('Run', 'Выполнить'),
          destructive: true,
        ) ||
        !mounted)
      return;
    setState(() {
      results.clear();
      submitted = value;
      stopping = false;
      running = true;
    });
    try {
      await executeSelection(
        plan,
        value,
        current: widget.targets,
        cancelled: () => stopping || !mounted,
        update: (p, r) {
          if (mounted) setState(() => results[p] = r);
        },
      );
    } finally {
      if (mounted) setState(() => running = false);
    }
  }

  Widget agentCard() {
    final t = context.tr;
    final code = answer == null ? null : suggestion(answer!);
    return Panel(
      padding: 16,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Text(
            t('Codex on your computer', 'Codex на вашем компьютере'),
            style: Theme.of(context).textTheme.titleMedium,
          ),
          const SizedBox(height: 6),
          Text(
            t(
              'Open an SSH tab to your PC first. It needs Codex CLI signed in. Each request starts a new read-only task.',
              'Откройте SSH-вкладку с ПК, где выполнен вход в Codex CLI. Каждый запрос запускает новую задачу в режиме чтения.',
            ),
          ),
          const SizedBox(height: 12),
          DropdownButtonFormField<Target>(
            isExpanded: true,
            initialValue: desktop,
            decoration: InputDecoration(labelText: t('Computer', 'Компьютер')),
            items: [
              for (final p in choices)
                DropdownMenuItem(
                  value: p,
                  enabled: present(p, widget.targets),
                  child: Text(address(p.$1), overflow: TextOverflow.ellipsis),
                ),
            ],
            onChanged: busy
                ? null
                : (p) => setState(() {
                    desktop = p;
                    answer = null;
                  }),
          ),
          const SizedBox(height: 12),
          TextField(
            controller: task,
            minLines: 2,
            maxLines: 7,
            maxLength: 6000,
            enabled: !busy,
            enableSuggestions: false,
            autocorrect: false,
            enableIMEPersonalizedLearning: false,
            decoration: InputDecoration(
              hintText: t(
                'How can I check free disk space on FreeBSD?',
                'Как проверить место на диске во FreeBSD?',
              ),
            ),
          ),
          FilledButton.tonalIcon(
            onPressed:
                busy || desktop == null || !present(desktop!, widget.targets)
                ? null
                : ask,
            icon: const Icon(Icons.auto_awesome_outlined),
            label: Text(t('Ask Codex', 'Спросить Codex')),
          ),
          if (asking) const LinearProgressIndicator(),
          if (answer != null) ...[
            const Divider(height: 24),
            SelectableText(answer!),
            if (code != null)
              TextButton.icon(
                onPressed: busy ? null : () => setDraft(code),
                icon: const Icon(Icons.edit_note),
                label: Text(t('Review command', 'Проверить команду')),
              ),
          ],
        ],
      ),
    );
  }

  Widget resultCard(Target item, Execution result) {
    final t = context.tr;
    final msg = switch (result.outcome) {
      Outcome.success => t('Completed', 'Выполнено'),
      Outcome.failed =>
        t('Error', 'Ошибка') + ' · ' + result.data!.exitCode.toString(),
      Outcome.skipped => t('Skipped', 'Пропущено'),
      Outcome.unknown => t(
        'Unknown · check before retrying',
        'Исход неизвестен · проверьте перед повтором',
      ),
    };
    final data = result.data;
    final output = [
      if (data != null) data.stdout,
      if (data != null) data.stderr,
    ].where((s) => s.isNotEmpty).join('\n');
    return Padding(
      padding: const EdgeInsets.only(top: 10),
      child: Panel(
        padding: 14,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Text(
              address(item.$1),
              style: Theme.of(context).textTheme.titleSmall,
            ),
            Text(
              msg,
              style: TextStyle(
                color: result.outcome == Outcome.success
                    ? context.colors.primary
                    : context.colors.error,
              ),
            ),
            if (output.isNotEmpty) ...[
              const SizedBox(height: 8),
              ConstrainedBox(
                constraints: const BoxConstraints(maxHeight: 280),
                child: SingleChildScrollView(
                  child: SelectableText(
                    output,
                    style: const TextStyle(
                      fontFamily: 'monospace',
                      fontSize: 13,
                    ),
                  ),
                ),
              ),
              if (data?.truncated == true)
                Text(t('Output limited to 32 KiB', 'Показаны первые 32 КиБ')),
            ],
          ],
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final t = context.tr;
    final groups = choices
        .map((p) => p.$1.group)
        .where((g) => g.isNotEmpty)
        .toSet();
    return Scaffold(
      appBar: AppBar(
        title: Text(
          widget.agent
              ? t('Desktop agent', 'Агент на ПК')
              : t('Commands', 'Команды'),
        ),
      ),
      body: SafeArea(
        child: Align(
          alignment: Alignment.topCenter,
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 720),
            child: ListView(
              controller: scroll,
              padding: const EdgeInsets.fromLTRB(14, 8, 14, 30),
              children: [
                if (widget.agent) ...[agentCard(), const SizedBox(height: 14)],
                Panel(
                  key: review,
                  padding: 14,
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      Text(
                        t('SSH command', 'Команда SSH'),
                        style: Theme.of(context).textTheme.titleMedium,
                      ),
                      const SizedBox(height: 8),
                      TextField(
                        controller: draft,
                        enabled: !busy,
                        minLines: 2,
                        maxLines: 5,
                        autocorrect: false,
                        enableSuggestions: false,
                        enableIMEPersonalizedLearning: false,
                        style: const TextStyle(fontFamily: 'monospace'),
                        decoration: const InputDecoration(hintText: 'df -h'),
                      ),
                      const SizedBox(height: 8),
                      Wrap(
                        spacing: 6,
                        children: [
                          for (final value in [
                            'uptime',
                            'df -h',
                            'uname -a',
                            ...saved,
                          ])
                            InputChip(
                              label: Text(
                                value,
                                overflow: TextOverflow.ellipsis,
                                maxLines: 1,
                              ),
                              onPressed: busy ? null : () => setDraft(value),
                              onDeleted: !saving && saved.contains(value)
                                  ? () => changeSnippet(remove: value)
                                  : null,
                            ),
                          if (available)
                            ActionChip(
                              avatar: const Icon(Icons.bookmark_add_outlined),
                              label: Text(t('Save', 'Сохранить')),
                              onPressed: saving || busy
                                  ? null
                                  : () => changeSnippet(),
                            ),
                        ],
                      ),
                    ],
                  ),
                ),
                const SizedBox(height: 12),
                Panel(
                  padding: 12,
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      Text(
                        t('Active SSH sessions', 'Активные SSH-сессии') +
                            ' · ' +
                            selected.length.toString(),
                        style: Theme.of(context).textTheme.titleMedium,
                      ),
                      if (choices.length > 1)
                        Wrap(
                          spacing: 6,
                          children: [
                            for (final group in groups)
                              ActionChip(
                                label: Text(group),
                                onPressed: busy
                                    ? null
                                    : () => setState(() {
                                        selected.clear();
                                        selected.addAll(
                                          choices
                                              .where(
                                                (p) =>
                                                    p.$1.group == group &&
                                                    present(p, widget.targets),
                                              )
                                              .take(32),
                                        );
                                      }),
                              ),
                            TextButton(
                              onPressed: busy
                                  ? null
                                  : () => setState(selected.clear),
                              child: Text(t('Clear', 'Сбросить')),
                            ),
                          ],
                        ),
                      for (final item in choices)
                        CheckboxListTile(
                          contentPadding: EdgeInsets.zero,
                          value: selected.contains(item),
                          title: Text(item.$1.name),
                          subtitle: Text(
                            address(item.$1) +
                                (present(item, widget.targets)
                                    ? ''
                                    : t(' · offline', ' · отключён')),
                          ),
                          onChanged:
                              busy ||
                                  (!selected.contains(item) &&
                                      (selected.length >= 32 ||
                                          !present(item, widget.targets)))
                              ? null
                              : (on) => setState(() {
                                  if (on == true) {
                                    selected.add(item);
                                  } else {
                                    selected.remove(item);
                                  }
                                }),
                        ),
                      FilledButton.icon(
                        onPressed: busy || selected.isEmpty ? null : run,
                        icon: const Icon(Icons.fact_check_outlined),
                        label: Text(
                          t('Review and run', 'Проверить и выполнить'),
                        ),
                      ),
                      if (running) ...[
                        const LinearProgressIndicator(),
                        TextButton(
                          onPressed: stopping
                              ? null
                              : () => setState(() => stopping = true),
                          child: Text(
                            t(
                              'Skip pending commands',
                              'Пропустить оставшиеся команды',
                            ),
                          ),
                        ),
                      ],
                    ],
                  ),
                ),
                if (submitted != null) ...[
                  const SizedBox(height: 16),
                  SelectableText(
                    submitted!,
                    style: const TextStyle(fontFamily: 'monospace'),
                  ),
                ],
                for (final entry in results.entries)
                  resultCard(entry.key, entry.value),
              ],
            ),
          ),
        ),
      ),
    );
  }
}
