import Clutter from 'gi://Clutter';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import GObject from 'gi://GObject';
import St from 'gi://St';

import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import * as PanelMenu from 'resource:///org/gnome/shell/ui/panelMenu.js';
import * as PopupMenu from 'resource:///org/gnome/shell/ui/popupMenu.js';
import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';

import * as Panel from './panel.js';
import {isCancelled, shellQuote} from './util.js';
import {
    attachTooltip, barFill, box, historyChart, label, scrollLimit, scrollView, spacer, splitBar, verticalAdjustment,
} from './widgets.js';

const _ = Panel.translate;

// How often the open menu re-reads the snapshot. See `_setLive`.
const LIVE_INTERVAL_SECS = 30;

/// `PanelMenu.Button` builds either a real menu or a dummy one, and only the
/// real one takes items. This button always has the real one.
///
/// A free function rather than a getter on the class: an underscore-prefixed
/// member is the shell's own namespace on its own classes, and shadowing one
/// across five supported shell versions is not worth saving a call.
function popupOf(button: PanelMenu.Button): PopupMenu.PopupMenu {
    return button.menu as PopupMenu.PopupMenu;
}

// Registered from a static block rather than through the return value of
// `GObject.registerClass`, so the class keeps the constructor it declares:
// the wrapper type infers `new (...)` from the base class's `_init` instead.
// GJS routes `super(...)` here to `PanelMenu.Button.prototype._init`, so the
// shell still builds the button before this constructor's body runs.
class TokenGaugeIndicator extends PanelMenu.Button {
    static {GObject.registerClass(this);}

    declare _extension: Extension;
    declare _settings: Gio.Settings;
    declare _snapshot: Panel.Snapshot;
    declare _lastError: string;
    /// The selection follows the provider id, not the slot it sits in: a row
    /// that appears or drops out on a refresh would otherwise slide a
    /// different provider's numbers under whatever the user was reading.
    /// Empty means nothing chosen, so the pin still leads.
    declare _selectedProviderId: string;
    declare _updating: boolean;
    declare _pendingOverview: boolean | null;
    declare _savingOverview: boolean;
    declare _writing: boolean;
    declare _savedOverview: boolean | null;
    declare _writes: Array<() => void>;
    /// The history screen is a second screen over the panel: a year of bars
    /// does not belong above the limit gauges. Every range is already on the
    /// row, so cycling one is a re-render rather than another `--json`.
    declare _historyOpen: boolean;
    declare _historyRange: number;
    declare _tokenTab: string;
    declare _cancellable: Gio.Cancellable | null;
    declare _requestId: number;
    declare _timeoutId: number;
    declare _liveTimeoutId: number;
    declare _menuDirty: boolean;
    declare _revisionFile: string;
    declare _revisionMonitor: Gio.FileMonitor | null;
    declare _revisionSettleId: number;
    declare _settingsChangedId: number;

    declare _panelIcon: St.Icon;
    declare _panelGlyph: St.Label;
    declare _panelPercent: St.Label;
    declare _content: St.BoxLayout;
    declare _scroll: St.ScrollView;

    constructor(extension: Extension) {
        super(0.5, 'TokenGauge');

        this._extension = extension;
        this._settings = extension.getSettings();
        this._snapshot = Panel.emptySnapshot();
        this._lastError = '';
        this._selectedProviderId = '';
        this._updating = false;
        this._pendingOverview = null;
        this._savingOverview = false;
        this._writing = false;
        this._savedOverview = null;
        this._writes = [];
        this._historyOpen = false;
        this._historyRange = 0;
        this._tokenTab = '';
        this._cancellable = null;
        this._requestId = 0;
        this._timeoutId = 0;
        this._liveTimeoutId = 0;
        this._menuDirty = true;
        this._revisionFile = '';
        this._revisionMonitor = null;
        this._revisionSettleId = 0;

        const panelBox = box(false, {style_class: 'panel-status-menu-box tokengauge-panel'});
        this._panelIcon = new St.Icon({style_class: 'system-status-icon'});
        this._panelGlyph = new St.Label({style_class: 'tokengauge-panel-glyph', y_align: Clutter.ActorAlign.CENTER});
        this._panelPercent = new St.Label({style_class: 'tokengauge-panel-percent', y_align: Clutter.ActorAlign.CENTER});
        panelBox.add_child(this._panelIcon);
        panelBox.add_child(this._panelGlyph);
        panelBox.add_child(this._panelPercent);
        this.add_child(panelBox);
        // The icon's hover summary, on the button rather than on the box so it
        // covers the whole panel slot. Same sentence as the Plasma applet, the
        // tray and the Quickshell widget: the core resolves it, this maps the
        // tiers onto the shell theme.
        attachTooltip(this, () => this._barTooltipMarkup(), true);

        const item = new PopupMenu.PopupBaseMenuItem({reactive: false, can_focus: false});
        this._content = box(true, {style_class: 'tokengauge-menu', x_expand: true});
        this._scroll = scrollView(this._content, {
            style_class: 'tokengauge-scroll',
            x_expand: true,
            clip_to_allocation: true,
        });
        item.add_child(this._scroll);
        popupOf(this).addMenuItem(item);

        popupOf(this).connect('open-state-changed', (_popup: unknown, open: boolean) => {
            if (open) {
                this._updateScrollHeight();
                verticalAdjustment(this._scroll).value = 0;
            }
            if (open && this._menuDirty) {
                this._menuDirty = false;
                this._renderMenu();
            }
            this._setLive(open);
        });
        this.connect('scroll-event', (_actor: unknown, event: Clutter.Event) => this._onScroll(event));
        this._settingsChangedId = this._settings.connect('changed', (_s: Gio.Settings, key: string) => {
            if (key === 'refresh-interval')
                this._restartTimer();
            else
                this._render();
        });

        this._render();
        this._restartTimer();
    }

    // Middle click refreshes without opening the menu; the shell's own handling
    // of the other buttons (menu toggle) is left alone.
    override vfunc_event(event: Clutter.Event): boolean {
        if (event.type() === Clutter.EventType.BUTTON_PRESS &&
            event.get_button() === Clutter.BUTTON_MIDDLE) {
            this._action('--refresh');
            return Clutter.EVENT_STOP;
        }
        return super.vfunc_event(event);
    }

    _onScroll(event: Clutter.Event): boolean {
        const rows = this._rows;
        if (rows.length < 2)
            return Clutter.EVENT_PROPAGATE;
        const direction = event.get_scroll_direction();
        let delta;
        if (direction === Clutter.ScrollDirection.UP)
            delta = -1;
        else if (direction === Clutter.ScrollDirection.DOWN)
            delta = 1;
        else
            return Clutter.EVENT_PROPAGATE;
        const next = (this._selectedIndex + delta + rows.length) % rows.length;
        this._selectedProviderId = String(rows[next].provider);
        this._render();
        return Clutter.EVENT_STOP;
    }

    // ---- data ---------------------------------------------------------------

    _binary(): string {
        return this._settings.get_string('waybar-binary') || 'tokengauge-waybar';
    }

    // gnome-shell inherits the session PATH, which often lacks the user bin dirs
    // the installer drops the binaries into.
    // A superseded request must not touch shared state: its cancellation lands
    // after the newer request has already set it up.
    //
    // `onSettled` fires when *this* request ends, superseded or not. Anything
    // that owns a flag for the duration of its command has to clear it there:
    // clearing it in the shared completion path let an unrelated refresh
    // finishing mid-update put the Update button back to "Update".
    _run(
        command: string,
        onDone: (successful: boolean, stdout: string, stderr: string) => void,
        onSettled: (() => void) | null = null,
    ): void {
        this._cancel();
        const requestId = this._requestId;
        const isCurrent = () => requestId === this._requestId;
        this._cancellable = new Gio.Cancellable();
        const wrapped = `export PATH="$HOME/.local/bin:$HOME/bin:/usr/local/bin:$PATH"; ${command}`;
        let proc: Gio.Subprocess;
        try {
            proc = Gio.Subprocess.new(
                ['sh', '-c', wrapped],
                Gio.SubprocessFlags.STDOUT_PIPE | Gio.SubprocessFlags.STDERR_PIPE);
        } catch (e) {
            onSettled?.();
            this._lastError = `${e}`;
            this._render();
            return;
        }
        proc.communicate_utf8_async(null, this._cancellable, (source, result) => {
            let stdout: string | null;
            let stderr: string | null;
            try {
                [, stdout, stderr] = source!.communicate_utf8_finish(result);
            } catch (e) {
                if (!isCurrent())
                    return;
                onSettled?.();
                if (!isCancelled(e)) {
                    this._lastError = `${e}`;
                    this._render();
                }
                return;
            }
            try {
                if (isCurrent())
                    onDone(source!.get_successful(), stdout ?? '', stderr ?? '');
            } finally {
                if (isCurrent())
                    onSettled?.();
            }
        });
    }

    _refreshSnapshot(command: string, onSettled: (() => void) | null = null, view: boolean | null = null, write = false): void {
        if (this._writing) {
            this._writes.push(() => this._refreshSnapshot(command, onSettled, view, true));
            return;
        }
        this._writing = write;
        this._run(command, (successful, stdout, stderr) => {
            if (!successful) {
                this._lastError = (stderr || '').trim() || _('snapshot command failed');
                this._render();
                return;
            }
            if (view !== null)
                this._savedOverview = view;
            try {
                this._snapshot = JSON.parse(stdout) as Panel.Snapshot;
                if (this._snapshot.panel_options?.overview === this._savedOverview)
                    this._savedOverview = null;
                Panel.setStrings(this._snapshot.strings);
                this._lastError = '';
            } catch (e) {
                this._lastError = `parse error: ${e}`;
            }
            this._watchRevision();
            this._render();
        }, () => {
            this._writing = false;
            onSettled?.();
            if (!this._writing)
                this._writes.shift()?.();
        });
    }

    // Watch the few bytes the binary rewrites after every fetch, so a fetch by
    // the daemon or another frontend lands here at once instead of on the next
    // poll. The snapshot itself still only ever comes from `--json`.
    _watchRevision(): void {
        const path = this._snapshot?.revision_file || '';
        if (path === '' || path === this._revisionFile)
            return;
        this._stopWatchingRevision();
        this._revisionFile = path;
        try {
            this._revisionMonitor = Gio.File.new_for_path(path).monitor_file(
                Gio.FileMonitorFlags.NONE, null);
            // One in-place rewrite raises more than one event; coalesce them
            // into a single re-read.
            this._revisionMonitor.connect('changed', () => {
                if (this._revisionSettleId)
                    GLib.Source.remove(this._revisionSettleId);
                this._revisionSettleId = GLib.timeout_add(GLib.PRIORITY_DEFAULT, 250, () => {
                    this._revisionSettleId = 0;
                    if (!this._updating)
                        this._reload();
                    return GLib.SOURCE_REMOVE;
                });
            });
        } catch {
            // No watcher: the poll timer still carries the panel.
            this._revisionMonitor = null;
            this._revisionFile = '';
        }
    }

    _stopWatchingRevision(): void {
        if (this._revisionSettleId) {
            GLib.Source.remove(this._revisionSettleId);
            this._revisionSettleId = 0;
        }
        if (this._revisionMonitor) {
            this._revisionMonitor.cancel();
            this._revisionMonitor = null;
        }
        this._revisionFile = '';
    }

    _reload(): void {
        if (this._writing)
            return;
        this._refreshSnapshot(`${shellQuote(this._binary())} --json`);
    }

    _action(flag: string, arg?: string): void {
        const bin = shellQuote(this._binary());
        const suffix = arg === undefined ? '' : ` ${shellQuote(arg)}`;
        this._refreshSnapshot(`${bin} ${flag}${suffix} && ${bin} --json`, null, null, flag.startsWith('--set-'));
    }

    // `--sync-setup` returns as soon as it has spawned a terminal, so the
    // snapshot read chained behind it is not waiting on the user. `&&` and a
    // kept stderr, exactly as `_applyUpdate` does it: with `;` the compound
    // command exits 0 whatever setup did, and "no terminal found" would be
    // dropped along with the exit status. Nothing needs refreshing after a
    // failure anyway - setup changes nothing until the user acts in the TUI.
    _openSyncSetup(): void {
        const bin = shellQuote(this._binary());
        this._refreshSnapshot(`${bin} --sync-setup >/dev/null && ${bin} --json`);
    }

    // --update's human-readable stdout is discarded so only the JSON payload
    // reaches JSON.parse; stderr still surfaces a failed update.
    _applyUpdate(): void {
        this._updating = true;
        this._render();
        const bin = shellQuote(this._binary());
        this._refreshSnapshot(`${bin} --update >/dev/null && ${bin} --json`, () => {
            this._updating = false;
            this._render();
        });
    }

    get _selectedIndex(): number {
        const rows = this._rows;
        const chosen = rows.findIndex(row => String(row.provider) === this._selectedProviderId);
        if (chosen >= 0)
            return chosen;
        // Nothing chosen, or the chosen provider has gone: follow the pin. The
        // panel reports its percentage, and opening the menu on a different
        // provider reads as a bug.
        const pinned = String(this._snapshot.primary || '').toLowerCase();
        if (pinned !== '') {
            const pin = rows.findIndex(row => String(row.provider).toLowerCase() === pinned);
            if (pin >= 0)
                return pin;
        }
        return 0;
    }

    _restartTimer(): void {
        if (this._timeoutId)
            GLib.Source.remove(this._timeoutId);
        const interval = Math.max(15, this._settings.get_int('refresh-interval'));
        this._timeoutId = GLib.timeout_add_seconds(GLib.PRIORITY_DEFAULT, interval, () => {
            // A periodic poll would cancel the in-flight --update read and leave
            // the button stuck on "Updating…" until the next tick.
            if (!this._updating)
                this._reload();
            return GLib.SOURCE_CONTINUE;
        });
        this._reload();
    }

    // The menu is open, so the snapshot is re-read on a much shorter cycle than
    // the poll. A reset time is counted against the clock at render time, which
    // means the countdown only moves when `--json` runs again - a menu left open
    // otherwise keeps the countdown it opened with. The binary serves the
    // snapshot it already has and refetches only once that snapshot has aged
    // past `refresh_secs`, so this costs a subprocess, not a provider call.
    _setLive(live: boolean): void {
        if (this._liveTimeoutId) {
            GLib.Source.remove(this._liveTimeoutId);
            this._liveTimeoutId = 0;
        }
        if (!live)
            return;
        if (!this._updating) {
            // `;`, not `&&`: a binary older than this extension refuses the flag,
            // and the panel still has to read the snapshot.
            const bin = shellQuote(this._binary());
            this._refreshSnapshot(`${bin} --panel-opened >/dev/null 2>&1; ${bin} --json`);
        }
        this._liveTimeoutId = GLib.timeout_add_seconds(GLib.PRIORITY_DEFAULT, LIVE_INTERVAL_SECS, () => {
            // A poll would cancel an in-flight `--update` read and leave the
            // button stuck on "Updating…", exactly as it would on the long timer.
            if (!this._updating)
                this._reload();
            return GLib.SOURCE_CONTINUE;
        });
    }

    // Also invalidates the in-flight request, so a queued callback cannot render
    // through a destroyed indicator.
    //
    // The subprocess is deliberately left to finish. The only long command here
    // is `--update`, which stages a download and renames it into place; killing
    // it halfway is worse than letting a process we stopped listening to run to
    // completion, and the binary is the one that knows how to do that safely.
    _cancel(): void {
        this._requestId++;
        if (this._cancellable) {
            this._cancellable.cancel();
            this._cancellable = null;
        }
    }

    // ---- helpers ------------------------------------------------------------

    get _rows(): Panel.Row[] {
        return this._snapshot.rows || [];
    }

    get _row(): Panel.Row | null {
        const rows = this._rows;
        if (rows.length === 0)
            return null;
        return rows[this._selectedIndex];
    }

    // Pango for the panel button's tooltip. The lines are the core's; only the
    // tier colours and the escaping are the shell's.
    _barTooltipMarkup(): string {
        // The popup already carries all of this and sits directly under the
        // button, so a tooltip over it would be the same figures twice.
        if (popupOf(this).isOpen)
            return '';
        const tip = this._row?.bar_tooltip;
        if (!tip)
            return '';
        const escape = (value: string) => String(value ?? '')
            .replace(/&/g, '&amp;')
            .replace(/</g, '&lt;')
            .replace(/>/g, '&gt;');
        const lines = (tip.lines || []).map(line => {
            const value = `<b>${escape(line.value)}</b>`;
            // `normal` carries no tier - a spend figure has no threshold to
            // tint against - and colouring it would read it as dim.
            return `${escape(line.label)}: ${line.tone === 'normal'
                ? value
                : `<span color="${this._toneColor(line.tone)}">${value}</span>`}`;
        });
        return [`<b>${escape(tip.title)}</b>`, ...lines].join('\n');
    }

    _theme(): Panel.Theme {
        return {...Panel.FALLBACK_THEME, ...(this._snapshot.theme || {})};
    }

    // The headline number and its tier come off the row's `bar`, resolved by
    // the core under the configured window. This used to pick the window here
    // and carry its own copy of the 50/80 boundaries to tint it with.
    _bar(row: Panel.Row | null): Panel.Bar {
        return row?.bar ?? {percent: null, tone: 'dim'};
    }

    _providerGicon(row: Panel.Row | null): Gio.Icon | null {
        if (!row?.icon_svg)
            return null;
        const file = Gio.File.new_for_path(row.icon_svg);
        if (!file.query_exists(null))
            return null;
        return new Gio.FileIcon({file});
    }

    _providerIcon(row: Panel.Row | null, size: number): St.Icon | null {
        const gicon = this._providerGicon(row);
        return gicon ? new St.Icon({gicon, icon_size: size}) : null;
    }

    // ---- rendering ----------------------------------------------------------

    _render(): void {
        this._renderPanel();
        if (popupOf(this).isOpen) {
            this._menuDirty = false;
            this._renderMenu();
        } else {
            this._menuDirty = true;
        }
    }

    _renderPanel(): void {
        const row = this._row;
        const bar = this._bar(row);
        const gicon = this._providerGicon(row);

        this._panelIcon.visible = gicon !== null;
        if (gicon)
            this._panelIcon.gicon = gicon;
        this._panelGlyph.visible = !gicon && !!row?.glyph;
        if (this._panelGlyph.visible && row) {
            this._panelGlyph.text = row.glyph;
            this._panelGlyph.style = `color: ${row.color || this._theme().dim};`;
        }
        if (!gicon && !this._panelGlyph.visible) {
            this._panelIcon.visible = true;
            this._panelIcon.gicon = Gio.ThemedIcon.new('utilities-system-monitor-symbolic');
        }

        this._panelPercent.visible = this._settings.get_boolean('show-percent');
        this._panelPercent.text =
            bar.percent === null || bar.percent === undefined ? '—' : `${bar.percent}%`;
        this._panelPercent.style = `color: ${this._toneColor(bar.tone)};`;
    }

    _updateScrollHeight(): void {
        const monitor = Main.layoutManager.findMonitorForActor(this) ?? Main.layoutManager.primaryMonitor;
        if (!monitor)
            return;
        const workArea = Main.layoutManager.getWorkAreaForMonitor(monitor.index);
        const scale = St.ThemeContext.get_for_stage(global.stage).scale_factor;
        this._scroll.style = `max-height: ${scrollLimit(workArea.height, scale)}px;`;
    }

    _renderMenu(): void {
        this._content.destroy_all_children();
        this._content.add_child(this._header());

        const errors = this._snapshot.errors || [];
        if (this._lastError || errors.length > 0) {
            const text = this._lastError ||
                errors.map(e => `${e.provider || '?'}: ${e.message || e.raw || 'error'}`).join('\n');
            this._content.add_child(label(text, 'tokengauge-error', `color: ${this._theme().red};`));
        }

        if (this._snapshot.update?.available)
            this._content.add_child(this._updateBanner());

        if (this._overview()) {
            for (const row of this._rows)
                this._content.add_child(this._summary(row));
            return;
        }
        if (this._rows.length > 0)
            this._content.add_child(this._tabStrip());

        const row = this._row;
        if (!row) {
            this._content.add_child(label(_('No provider data yet.'), 'tokengauge-dim'));
            return;
        }

        this._content.add_child(this._providerCard(row));

        if (this._historyOpen) {
            this._content.add_child(this._historyScreen(row));
        } else {
            // The core hands over an ordered list of sections, each naming its
            // own kind; one builder per kind draws it. A new section in the
            // core appears here with no edit to this file.
            const tabs = row.token_tabs ?? [];
            const active = tabs.find(tab => tab.value === this._tokenTab) ?? tabs[0];
            for (const section of row.panel || []) {
                const tabbed = tabs.some(tab => tab.value === section.id);
                if (!tabbed || section.id === active?.value)
                    this._content.add_child(this._section(section, tabbed ? tabs : []));
            }

            this._content.add_child(this._pinSection());
        }

        if (row.updated)
            this._content.add_child(label(`${_('Updated')} ${row.updated}`, 'tokengauge-footer'));
    }

    /// The history screen. Every string comes off the row; the chart is the
    /// only part this file decides.
    _historyScreen(row: Panel.Row): St.BoxLayout {
        const history = row.history || {};
        const screen = box(true, {style_class: 'tokengauge-section', x_expand: true});
        screen.add_child(label(_('History'), 'tokengauge-section-title'));

        const series = Array.isArray(history.series) ? history.series : [];
        const index = Math.min(this._historyRange, Math.max(0, series.length - 1));

        const strip = box(false, {style_class: 'tokengauge-tabs', x_expand: true});
        series.forEach((entry, at) => {
            const button = new St.Button({
                style_class: at === index
                    ? 'tokengauge-tab tokengauge-tab-active' : 'tokengauge-tab',
                label: entry.label,
                can_focus: true,
            });
            button.connect('clicked', () => {
                this._historyRange = at;
                this._render();
            });
            strip.add_child(button);
        });
        screen.add_child(strip);

        const current = series[index];
        if (!current) {
            screen.add_child(label(_('No history yet.'), 'tokengauge-dim'));
            return screen;
        }

        screen.add_child(label(
            current.token_summary ?? `${current.total_usd}  ·  ${current.total_tokens} ${_('tokens')}` +
            `  ·  ${_('avg')} ${current.average_usd}`,
            'tokengauge-card-title'));

        if (current.empty) {
            screen.add_child(label(_('Nothing spent in this range.'), 'tokengauge-dim'));
        } else {
            // The fill stays the series colour: `partial` already carries the
            // "in progress" signal as reduced alpha, and taking the dim tone
            // as well drew that step as a ghost rather than as data.
            const fill = (p: Panel.HistoryPoint) =>
                (p.tone === 'critical' ? this._theme().red : this._theme().neutral);
            screen.add_child(historyChart(current.points, fill, 140));
            const edges = box(false, {x_expand: true});
            edges.add_child(label(current.points[0].full_label, 'tokengauge-footer'));
            edges.add_child(spacer());
            edges.add_child(label(
                current.points[current.points.length - 1].full_label, 'tokengauge-footer'));
            screen.add_child(edges);
        }

        const notes = [history.covers].concat(history.notes || []).filter(Boolean).join('  ·  ');
        if (notes)
            screen.add_child(label(notes, 'tokengauge-footer'));
        return screen;
    }

    _iconButton(iconName: string, tooltip: string, onClick: () => void, hint?: string): St.Button {
        const button = new St.Button({
            style_class: 'tokengauge-icon-button',
            child: new St.Icon({icon_name: iconName, icon_size: 16}),
            can_focus: true,
        });
        button.accessible_name = tooltip;
        button.connect('clicked', () => {
            if (button.opacity === 0 && !button.has_key_focus()) {
                button.opacity = 255;
                return;
            }
            onClick();
        });
        // An icon theme draws these however it likes - Adwaita's browser is a
        // leaf - so a pointer is told what each one does, not just a screen
        // reader. `hint` adds what the icon cannot show at all.
        return attachTooltip(button, hint ? `${tooltip}\n${hint}` : tooltip);
    }

    _overview(): boolean {
        return !this._historyOpen && this._rows.length > 1 &&
            (this._pendingOverview ?? this._savedOverview ?? !!this._snapshot.panel_options?.overview);
    }

    _setOverview(overview: boolean): void {
        this._pendingOverview = overview;
        verticalAdjustment(this._scroll).value = 0;
        this._render();
        if (this._savingOverview)
            return;
        const bin = shellQuote(this._binary());
        this._savingOverview = true;
        this._refreshSnapshot(`${bin} --set-panel overview=${overview} && { ${bin} --json || :; }`, () => {
            this._savingOverview = false;
            const next = this._pendingOverview;
            this._pendingOverview = null;
            if (next !== null && next !== overview) {
                this._setOverview(next);
                return;
            }
            if (next !== null && next !== this._overview())
                this._render();
        }, overview, true);
    }

    _start(row: Panel.Row): St.Button {
        return this._iconButton('utilities-terminal-symbolic', _('Start session') + ' · ' + row.label,
            () => this._action('--launch', row.provider));
    }

    _reveal(zone: St.BoxLayout, items: Clutter.Actor[], focus?: Clutter.Actor[]): void {
        zone.reactive = true;
        zone.track_hover = true;
        const buttons = focus ?? zone.get_children().filter(child => child instanceof St.Button);
        const update = () => {
            const visible = zone.hover || buttons.some(button => button.has_key_focus());
            for (const item of items)
                item.opacity = visible ? 255 : 0;
        };
        zone.connect('notify::hover', update);
        for (const button of buttons) {
            button.connect('key-focus-in', update);
            button.connect('key-focus-out', update);
        }
        update();
    }

    _summary(row: Panel.Row): St.BoxLayout {
        const area = box(true, {style_class: 'tokengauge-summary', x_expand: true});
        const title = box(false, {style_class: 'tokengauge-card'});
        const icon = this._providerIcon(row, 18);
        if (icon)
            title.add_child(icon);
        title.add_child(label(row.label, 'tokengauge-card-title'));
        title.add_child(label(row.plan_label || '', 'tokengauge-dim'));
        const details = new St.Button({child: title, can_focus: true, x_expand: true,
            x_align: Clutter.ActorAlign.START, style_class: 'tokengauge-icon-button'});
        details.connect('clicked', () => {
            this._selectedProviderId = row.provider;
            this._setOverview(false);
        });
        const pinned = this._snapshot.primary?.toLowerCase() === row.provider.toLowerCase();
        const pin = this._iconButton(pinned ? 'starred-symbolic' : 'non-starred-symbolic',
            _('Pin to bar'), () => this._action('--set-primary', pinned ? 'highest' : row.provider));
        const actions = box(false, {style_class: 'tokengauge-header'});
        actions.add_child(pin);
        if (row.can_launch)
            actions.add_child(this._start(row));
        const top = box(false, {x_expand: true});
        top.add_child(details);
        top.add_child(actions);
        area.add_child(top);
        const reveal: Clutter.Actor[] = pinned ? [] : [pin];
        for (const line of row.overview || []) {
            const meter = box(false, {style_class: 'tokengauge-card', x_expand: true});
            const color = this._toneColor(line.tone);
            meter.add_child(label(line.label, line.fraction === null ? 'tokengauge-dim' :
                'tokengauge-dim tokengauge-overview-label'));
            const value = label(line.value, 'tokengauge-meter-value', 'color: ' + color + ';');
            meter.add_child(value);
            if (line.fraction !== null) {
                value.style_class += ' tokengauge-overview-value';
                if (line.tone !== 'critical')
                    reveal.push(value);
                const track = new St.Widget({style_class: 'tokengauge-overview-track',
                    layout_manager: new Clutter.BinLayout(), x_expand: true, y_align: Clutter.ActorAlign.CENTER});
                track.add_child(barFill(line.fraction, 3, 'tokengauge-meter-fill', 'color: ' + color + ';', line.marker));
                meter.add_child(track);
                meter.add_child(label(line.reset, 'tokengauge-dim tokengauge-overview-reset'));
            }
            area.add_child(attachTooltip(meter, line.tooltip || ''));
        }
        this._reveal(area, reveal, [details, ...actions.get_children()]);
        return area;
    }

    _header(): St.BoxLayout {
        const header = box(false, {style_class: 'tokengauge-header', x_expand: true});
        header.add_child(label(this._overview() ? _('Overview') : 'TokenGauge', 'tokengauge-title'));
        header.add_child(spacer());
        header.add_child(this._iconButton('view-refresh-symbolic', _('Refresh'),
            () => this._action('--refresh'),
            this._row?.refresh_hint));
        header.add_child(this._iconButton('web-browser-symbolic', _('Open dashboard'),
            () => {
                popupOf(this).close();
                this._action('--open=dashboard');
            }));
        header.add_child(this._iconButton(
            this._historyOpen ? 'go-previous-symbolic' : 'org.gnome.Settings-usage-symbolic',
            this._historyOpen ? _('Back to the panel') : _('History'),
            () => {
                this._historyOpen = !this._historyOpen;
                this._render();
            }));
        header.add_child(this._iconButton('folder-remote-symbolic', _('Set up fleet sync'),
            () => {
                popupOf(this).close();
                this._openSyncSetup();
            }));
        if (this._snapshot.remuda?.serving) {
            header.add_child(this._iconButton('system-users-symbolic', _('Open remuda'),
                () => {
                    popupOf(this).close();
                    this._action('--open=remuda');
                }));
            header.add_child(this._iconButton('list-add-symbolic', _('Add an account in remuda'),
                () => {
                    popupOf(this).close();
                    this._action('--open=remuda-add');
                }));
        }
        if (!this._historyOpen)
            this._reveal(header, header.get_children().slice(2));
        if (this._rows.length > 1 && !this._historyOpen)
            header.add_child(this._iconButton('view-list-symbolic', this._overview() ? _('Details') : _('Overview'),
                () => this._setOverview(!this._overview())));
        header.add_child(this._iconButton('emblem-system-symbolic', _('Settings'),
            () => {
                popupOf(this).close();
                this._extension.openPreferences();
            }));
        return header;
    }

    _updateBanner(): St.BoxLayout {
        const banner = box(false, {style_class: 'tokengauge-banner', x_expand: true});
        const latest = this._snapshot.update?.latest;
        const upgradedBy = this._snapshot.update?.upgraded_by;
        let text = latest ? `${_('Update available')}: v${latest}` : _('Update available');
        if (upgradedBy)
            text += ` - ${_('upgrade it with')} ${upgradedBy}`;
        banner.add_child(label(text, 'tokengauge-update-text', `color: ${this._theme().green};`));
        // `--update` refuses a binary a package manager owns.
        if (upgradedBy)
            return banner;
        banner.add_child(spacer());
        const button = new St.Button({
            style_class: 'tokengauge-button',
            label: this._updating ? _('Updating…') : _('Update'),
            can_focus: true,
            reactive: !this._updating,
        });
        button.connect('clicked', () => this._applyUpdate());
        banner.add_child(button);
        return banner;
    }

    _tabStrip(): St.BoxLayout {
        const strip = box(false, {style_class: 'tokengauge-tabs', x_expand: true});
        this._rows.forEach((row, index) => {
            const content = box(false, {style_class: 'tokengauge-tab-content'});
            const icon = this._providerIcon(row, 14);
            if (icon)
                content.add_child(icon);
            content.add_child(new St.Label({
                text: row.label || row.provider,
                y_align: Clutter.ActorAlign.CENTER,
            }));
            const selected = index === this._selectedIndex;
            const button = new St.Button({
                style_class: selected ? 'tokengauge-tab tokengauge-tab-active' : 'tokengauge-tab',
                child: content,
                can_focus: true,
            });
            button.connect('clicked', () => {
                this._selectedProviderId = String(row.provider);
                this._render();
            });
            strip.add_child(button);
        });
        return strip;
    }

    _providerCard(row: Panel.Row): St.BoxLayout {
        const card = box(false, {style_class: 'tokengauge-card', x_expand: true});
        const icon = this._providerIcon(row, 22);
        if (icon)
            card.add_child(icon);
        const text = box(true, {x_expand: true});
        text.add_child(label(row.label || row.provider, 'tokengauge-card-title'));
        const subtitle = [row.plan_label, row.source].filter(Boolean).join(' · ');
        if (subtitle)
            text.add_child(label(subtitle, 'tokengauge-dim'));
        card.add_child(text);
        if (row.can_launch)
            card.add_child(this._start(row));
        if (row.stale)
            card.add_child(label(_('stale'), 'tokengauge-dim', `color: ${this._theme().yellow};`));
        return card;
    }

    /// A tone name from the core, mapped onto the snapshot theme.
    _toneColor(tone: Panel.Tone): string {
        const t = this._theme();
        switch (tone) {
        case 'good': return t.green;
        case 'warn': return t.yellow;
        case 'critical': return t.red;
        case 'dim': return t.dim;
        default: return t.neutral;
        }
    }

    _section(section: Panel.Section, tabs: Panel.TokenTab[]): St.BoxLayout {
        const box_ = box(true, {style_class: 'tokengauge-section', x_expand: true});
        const active = tabs.find(tab => tab.value === section.id);
        if (active) {
            const strip = box(false, {style_class: 'tokengauge-tabs', x_expand: true});
            strip.add_child(label(active.heading, 'tokengauge-section-title'));
            strip.add_child(spacer());
            for (const tab of tabs) {
                const button = new St.Button({
                    style_class: tab === active ? 'tokengauge-tab tokengauge-tab-active' : 'tokengauge-tab',
                    label: tab.label,
                    can_focus: true,
                });
                button.connect('clicked', () => {
                    this._tokenTab = tab.value;
                    this._render();
                });
                strip.add_child(button);
            }
            box_.add_child(strip);
        } else {
            box_.add_child(label(section.title, 'tokengauge-section-title'));
        }
        if (section.note)
            box_.add_child(label(section.note, 'tokengauge-dim tokengauge-section-note'));
        for (const row of section.rows) {
            switch (section.kind) {
            case 'meters': box_.add_child(this._meter(row)); break;
            case 'bars': box_.add_child(this._barRow(row)); break;
            case 'rows': box_.add_child(this._keyRow(row)); break;
            }
        }
        return box_;
    }

    // Label and value on one line, a full-width bar under it, then the reset
    // note and the pace badge.
    _meter(row: Panel.SectionRow): St.BoxLayout {
        const meter = box(true, {style_class: 'tokengauge-meter', x_expand: true});

        const top = box(false, {x_expand: true});
        top.add_child(label(row.label, 'tokengauge-meter-label'));
        top.add_child(spacer());
        top.add_child(label(row.value, 'tokengauge-meter-value',
            `color: ${this._toneColor(row.tone)};`));
        meter.add_child(top);

        const segments = row.segments || [];
        if (segments.length > 0) {
            meter.add_child(splitBar(segments, tone => this._toneColor(tone), [1, 1, 1, 0.12]));
        } else {
            const track = new St.Widget({
                style_class: 'tokengauge-meter-track',
                layout_manager: new Clutter.BinLayout(),
                x_expand: true,
            });
            track.add_child(barFill(row.fraction, 4, 'tokengauge-meter-fill',
                `color: ${this._toneColor(row.tone)};`));
            meter.add_child(track);
        }

        if (row.footnote || row.badge) {
            const trailing = box(false, {x_expand: true});
            if (row.footnote)
                trailing.add_child(label(row.footnote, 'tokengauge-dim'));
            if (row.badge) {
                trailing.add_child(label(`  ·  ${row.badge}`, 'tokengauge-dim',
                    `color: ${this._toneColor(row.badge_tone)};`));
            }
            trailing.add_child(spacer());
            meter.add_child(trailing);
        }
        return attachTooltip(meter, row.tooltip);
    }

    // One line per row with the share bar filling the row behind the text, so a
    // seven-day list and a model breakdown both stay on one screen.
    _barRow(row: Panel.SectionRow): St.Widget {
        const wrap = new St.Widget({
            style_class: 'tokengauge-bar-row',
            layout_manager: new Clutter.BinLayout(),
            x_expand: true,
        });
        wrap.add_child(barFill(row.fraction, 3, 'tokengauge-bar-fill'));

        const line = box(false, {x_expand: true, style_class: 'tokengauge-bar-text'});
        const weight = row.emphasized ? 'font-weight: bold;' : '';
        line.add_child(label(row.label, 'tokengauge-cost-label', weight));
        line.add_child(spacer());
        const value = row.suffix ? `${row.value}  ·  ${row.suffix}` : row.value;
        line.add_child(label(value, 'tokengauge-cost-value', weight));
        wrap.add_child(line);
        return attachTooltip(wrap, row.tooltip);
    }

    // Label and value on one line; a badge and a suffix drop to a caption line
    // under it, because beside the label the two of them leave a sentence
    // fighting over what is left of a narrow popup. The caption tracks the
    // right edge, where the figure it qualifies sits.
    _keyRow(row: Panel.SectionRow): St.BoxLayout {
        const wrap = box(true, {x_expand: true});

        const line = box(false, {x_expand: true});
        line.add_child(label(row.label, 'tokengauge-cost-label'));
        line.add_child(spacer());
        line.add_child(label(row.value, 'tokengauge-cost-value'));
        wrap.add_child(line);

        if (row.badge || row.suffix) {
            const caption = box(false, {x_expand: true});
            caption.add_child(spacer());
            if (row.badge) {
                caption.add_child(label(row.badge, 'tokengauge-dim',
                    `color: ${this._toneColor(row.badge_tone)};`));
            }
            // The separator divides a badge from a suffix, so a row with no
            // badge must not open on one.
            if (row.suffix)
                caption.add_child(label(row.badge ? `  ·  ${row.suffix}` : row.suffix, 'tokengauge-dim'));
            wrap.add_child(caption);
        }
        return attachTooltip(wrap, row.tooltip);
    }

    _pinSection(): St.BoxLayout {
        const section = box(true, {style_class: 'tokengauge-section', x_expand: true});
        section.add_child(label(_('Pin to bar'), 'tokengauge-section-title'));

        const strip = box(false, {style_class: 'tokengauge-tabs', x_expand: true});
        // `--set-primary highest` clears the pin; the bar then shows the first
        // enabled provider, not the busiest one.
        const choices = [{name: 'highest', text: _('Highest usage')}].concat(
            this._rows.map(row => ({
                name: (row.provider || '').toLowerCase(),
                text: row.label || row.provider,
            })));
        const current = this._snapshot.primary || 'highest';
        for (const choice of choices) {
            const active = choice.name === current;
            const button = new St.Button({
                style_class: active ? 'tokengauge-tab tokengauge-tab-active' : 'tokengauge-tab',
                label: choice.text,
                can_focus: true,
            });
            button.connect('clicked', () => this._action('--set-primary', choice.name));
            strip.add_child(button);
        }
        section.add_child(strip);
        return section;
    }

    override destroy(): void {
        if (this._timeoutId) {
            GLib.Source.remove(this._timeoutId);
            this._timeoutId = 0;
        }
        this._setLive(false);
        if (this._settingsChangedId) {
            this._settings.disconnect(this._settingsChangedId);
            this._settingsChangedId = 0;
        }
        this._stopWatchingRevision();
        this._pendingOverview = null;
        this._writes = [];
        this._cancel();
        super.destroy();
    }
}

export default class TokenGaugeExtension extends Extension {
    declare _indicator: TokenGaugeIndicator | null;

    override enable(): void {
        this._indicator = new TokenGaugeIndicator(this);
        Main.panel.addToStatusArea(this.uuid, this._indicator);
    }

    override disable(): void {
        this._indicator?.destroy();
        this._indicator = null;
    }
}
