import Adw from 'gi://Adw';
import Gio from 'gi://Gio';
import Gtk from 'gi://Gtk';

import {ExtensionPreferences, gettext as _} from 'resource:///org/gnome/Shell/Extensions/js/extensions/prefs.js';

import * as Panel from './panel.js';
import {isCancelled, shellQuote} from './util.js';

type RunCallback = (successful: boolean, stdout: string, stderr: string) => void;

// gnome-shell and gnome-extensions-app both inherit the session PATH, which
// often lacks the user bin dirs the installer drops the binaries into.
function run(command: string, cancellable: Gio.Cancellable, callback: RunCallback): void {
    const wrapped = `export PATH="$HOME/.local/bin:$HOME/bin:/usr/local/bin:$PATH"; ${command}`;
    let proc: Gio.Subprocess;
    try {
        proc = Gio.Subprocess.new(
            ['sh', '-c', wrapped],
            Gio.SubprocessFlags.STDOUT_PIPE | Gio.SubprocessFlags.STDERR_PIPE);
    } catch (e) {
        callback(false, '', `${e}`);
        return;
    }
    proc.communicate_utf8_async(null, cancellable, (source, result) => {
        try {
            const [, stdout, stderr] = source!.communicate_utf8_finish(result);
            callback(source!.get_successful(), stdout ?? '', stderr ?? '');
        } catch (e) {
            if (isCancelled(e))
                return;
            callback(false, '', `${e}`);
        }
    });
}

function providerLabel(snapshot: Panel.Snapshot, name: string): string {
    const entry = (snapshot.provider_catalog || []).find(e => e.id === name);
    return entry ? entry.label : name.charAt(0).toUpperCase() + name.slice(1);
}

export default class TokenGaugePreferences extends ExtensionPreferences {
    override async fillPreferencesWindow(window: Adw.PreferencesWindow): Promise<void> {
        const settings = this.getSettings();
        // Callbacks touch rows that die with the window.
        const cancellable = new Gio.Cancellable();
        window.connect('close-request', () => cancellable.cancel());
        const page = new Adw.PreferencesPage();
        window.add(page);

        const panel = new Adw.PreferencesGroup({title: _('Panel')});
        page.add(panel);

        const binary = new Adw.EntryRow({
            title: _('TokenGauge binary'),
            show_apply_button: true,
        });
        binary.text = settings.get_string('waybar-binary');
        binary.connect('apply', () => settings.set_string('waybar-binary', binary.text));
        panel.add(binary);

        const interval = new Adw.SpinRow({
            title: _('Refresh interval'),
            subtitle: _('Seconds between snapshot reads'),
            adjustment: new Gtk.Adjustment({lower: 15, upper: 3600, step_increment: 5}),
        });
        settings.bind('refresh-interval', interval, 'value', Gio.SettingsBindFlags.DEFAULT);
        panel.add(interval);

        const showPercent = new Adw.SwitchRow({
            title: _('Show percent in panel'),
            subtitle: _('Off shows only the provider icon'),
        });
        settings.bind('show-percent', showPercent, 'active', Gio.SettingsBindFlags.DEFAULT);
        panel.add(showPercent);

        const providers = new Adw.PreferencesGroup({
            title: _('Providers'),
            description: _('Written to ~/.config/tokengauge/config.toml, shared with the Waybar module'),
        });
        page.add(providers);
        this._fillProviders(settings, page, providers, cancellable);
    }

    // The provider list and their enabled state live in the shared config, not
    // in GSettings, so both come from the snapshot the binary emits.
    _fillProviders(
        settings: Gio.Settings,
        page: Adw.PreferencesPage,
        group: Adw.PreferencesGroup,
        cancellable: Gio.Cancellable,
    ): void {
        const status = new Adw.ActionRow({title: _('Reading providers…')});
        group.add(status);

        const bin = () => shellQuote(settings.get_string('waybar-binary') || 'tokengauge-waybar');

        // Both versions, because the extension and the binary are installed
        // separately: `--update` replaces binaries, and until the extension is
        // reinstalled it keeps driving whatever JavaScript this box already had.
        // Showing only one of them is what made that skew invisible.
        const credentials = new Adw.PreferencesGroup({
            title: _('Several credentials'),
            description: _('How a provider with several stored logins is drawn'),
            visible: false,
        });

        const about = new Adw.PreferencesGroup({title: _('About')});
        const extensionVersion = this.metadata['version-name'] || null;
        const version = new Adw.ActionRow({
            title: _('TokenGauge'),
            subtitle: _('Reading version…'),
        });
        about.add(version);

        run(`${bin()} --version`, cancellable, (ok, stdout, stderr) => {
            if (!ok) {
                version.subtitle = (stderr || '').trim().split('\n')[0] ||
                    _('could not read the version');
                return;
            }
            const binaryVersion = (stdout || '').trim().split(/\s+/).pop();
            if (!extensionVersion || extensionVersion === binaryVersion) {
                version.subtitle = `v${binaryVersion}`;
                return;
            }
            version.subtitle =
                _('extension v%s, binary v%s - reinstall the extension: %s --install-frontend gnome')
                    .format(extensionVersion, binaryVersion, 'tokengauge');
        });

        run(`${bin()} --json`, cancellable, (successful, stdout, stderr) => {
            if (!successful) {
                status.title = _('Could not read providers');
                status.subtitle = (stderr || '').trim().split('\n')[0] || _('snapshot command failed');
                return;
            }
            let snapshot: Panel.Snapshot;
            try {
                snapshot = JSON.parse(stdout) as Panel.Snapshot;
            } catch (e) {
                status.title = _('Could not read providers');
                status.subtitle = `${e}`;
                return;
            }
            Panel.setStrings(snapshot.strings);
            const names = snapshot.providers || [];
            if (names.length === 0) {
                status.title = _('No provider list in the snapshot');
                status.subtitle = _('Update TokenGauge to 0.15.0 or newer');
                return;
            }
            group.remove(status);
            this._fillPanelOptions(credentials, snapshot, bin, cancellable);

            const enabled = snapshot.enabled || [];
            for (const name of names) {
                const row = new Adw.SwitchRow({
                    title: providerLabel(snapshot, name),
                    subtitle: name === 'local' ? Panel.translate('Local counts tokens from self-hosted models in Pi, Codex and OpenCode.') : '',
                    active: enabled.includes(name),
                });
                // The row stays insensitive until its write lands, so a second
                // toggle cannot finish first and leave the config inverted, and
                // a failed write snaps the switch back to what the config holds.
                let confirmed = row.active;
                let reverting = false;
                row.connect('notify::active', () => {
                    if (reverting)
                        return;
                    const desired = row.active;
                    const arg = shellQuote(`${name}=${desired ? 'true' : 'false'}`);
                    row.sensitive = false;
                    run(`${bin()} --set-provider ${arg}`, cancellable, (ok, _out, err) => {
                        row.sensitive = true;
                        if (!ok) {
                            row.subtitle = (err || '').trim().split('\n')[0] ||
                                _('could not update the config');
                            reverting = true;
                            row.active = confirmed;
                            reverting = false;
                        } else {
                            confirmed = desired;
                            row.subtitle = '';
                        }
                    });
                });
                group.add(row);
            }
        });

        page.add(credentials);
        page.add(about);
    }

    // `[panel]` lives in the shared config like the providers do, so its state
    // comes from the snapshot and a change goes through `--set-panel`. A row
    // stays insensitive until its write lands and snaps back if it fails, for
    // the same reason the provider switches do.
    _fillPanelOptions(
        group: Adw.PreferencesGroup,
        snapshot: Panel.Snapshot,
        bin: () => string,
        cancellable: Gio.Cancellable,
    ): void {
        group.visible = true;
        const options = {...Panel.DEFAULT_PANEL_OPTIONS, ...(snapshot.panel_options || {})};
        const write = (
            row: Adw.ActionRow,
            key: string,
            value: string,
            revert: () => void,
        ) => {
            row.sensitive = false;
            run(`${bin()} --set-panel ${shellQuote(`${key}=${value}`)}`, cancellable, (ok, _out, err) => {
                row.sensitive = true;
                if (ok) {
                    row.subtitle = '';
                    return;
                }
                row.subtitle = (err || '').trim().split('\n')[0] || _('could not update the config');
                revert();
            });
        };

        const toggle = (title: string, key: 'active_credential_only' | 'split_bars') => {
            const row = new Adw.SwitchRow({title, active: options[key]});
            let confirmed = row.active;
            let reverting = false;
            row.connect('notify::active', () => {
                if (reverting)
                    return;
                const previous = confirmed;
                confirmed = row.active;
                write(row, key, confirmed ? 'true' : 'false', () => {
                    reverting = true;
                    row.active = previous;
                    confirmed = previous;
                    reverting = false;
                });
            });
            group.add(row);
        };
        toggle(_('Active credential only'), 'active_credential_only');

        const totals: Panel.PlansTotal[] = ['weighted', 'absolute'];
        const total = new Adw.ComboRow({
            title: _('ALL PLANS: weighted / absolute'),
            model: Gtk.StringList.new([_('Weighted'), _('Absolute')]),
            selected: Math.max(0, totals.indexOf(options.plans_total)),
        });
        let confirmedTotal = total.selected;
        let revertingTotal = false;
        total.connect('notify::selected', () => {
            if (revertingTotal)
                return;
            const previous = confirmedTotal;
            confirmedTotal = total.selected;
            write(total, 'plans_total', totals[total.selected] ?? 'weighted', () => {
                revertingTotal = true;
                total.selected = previous;
                confirmedTotal = previous;
                revertingTotal = false;
            });
        });
        group.add(total);

        toggle(_('Split ALL PLANS bars'), 'split_bars');

        const languages: Panel.Language[] = ['auto', 'en', 'fr'];
        const language = new Adw.ComboRow({
            title: _('Language'),
            model: Gtk.StringList.new([_('Follow the system'), 'English', 'Français']),
            selected: Math.max(0, languages.indexOf(options.language)),
        });
        let confirmedLanguage = language.selected;
        let revertingLanguage = false;
        language.connect('notify::selected', () => {
            if (revertingLanguage)
                return;
            const previous = confirmedLanguage;
            confirmedLanguage = language.selected;
            write(language, 'language', languages[language.selected] ?? 'auto', () => {
                revertingLanguage = true;
                language.selected = previous;
                confirmedLanguage = previous;
                revertingLanguage = false;
            });
        });
        group.add(language);
    }
}
