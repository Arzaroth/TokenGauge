// The GNOME extension, loaded in Node against a recorded panel.
//
// It is the largest frontend in the repository and the one furthest from a
// compiler's reach even now that it is typechecked: TypeScript proves the
// fields it reads exist, not that it draws them. This proves the second half -
// that a snapshot goes in and a panel comes out, with the sections the core
// resolved, in the order it resolved them.

import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {test} from 'node:test';

import Gio from 'gi://Gio';
import Clutter from 'gi://Clutter';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import * as Harness from './stubs/harness.js';
import {registered} from './stubs/GObject.js';

const EXTENSION = '../../build/frontends/gnome/tokengauge@arzaroth.github.io/extension.js';
const PANEL = new URL('../qml/fixtures/panel.json', import.meta.url);

const {default: TokenGaugeExtension} = await import(EXTENSION);
const panelJson = readFileSync(PANEL, 'utf8');
const panel = JSON.parse(panelJson);

/// An enabled extension with an indicator in the top bar, as `enable()` leaves
/// it: one snapshot already asked for and nothing answered yet.
function enabled(settings = {}) {
    Harness.reset();
    const extension = new TokenGaugeExtension();
    extension.settings = new Gio.Settings(settings);
    extension.enable();
    return {extension, indicator: extension._indicator};
}

/// Answer the snapshot request the extension has in flight.
function answer(body = panelJson, stderr = '', exit = 0) {
    const asked = Harness.find('--json');
    assert.ok(asked, 'nothing asked for a snapshot');
    asked.answer(body, stderr, exit);
    return asked;
}

/// The menu content box, which is where the whole panel is drawn.
function content(indicator) {
    return indicator._content;
}

/// Open the popup, which is what makes the extension render into it.
function open(indicator) {
    indicator.menu.open();
    return content(indicator);
}

function labelledTabs(box) {
    return Harness.byStyle(box, 'tokengauge-tab').filter(b => b.label !== '');
}

test('the indicator registers itself as a GObject class', () => {
    assert.ok(
        registered.length > 0,
        'a class GNOME Shell never registered is one it refuses to instantiate',
    );
});

test('opening the panel asks for current figures', () => {
    const {indicator} = enabled();
    answer();
    open(indicator);
    const asked = Harness.running.at(-1);
    assert.ok(asked.argv[2].includes('--panel-opened >/dev/null 2>&1;'));
    assert.ok(asked.argv[2].indexOf('--json') > asked.argv[2].indexOf('--panel-opened'));
});

test('the words it draws itself come from the snapshot', () => {
    const {indicator} = enabled();
    answer(JSON.stringify({...JSON.parse(panelJson), strings: {Settings: 'Réglages'}}));
    const settings = () => Harness.byStyle(content(indicator), 'tokengauge-icon-button')
        .find(b => b.child?.icon_name === 'emblem-system-symbolic');
    open(indicator);
    assert.equal(settings()?.accessible_name, 'Réglages');
    answer(panelJson);
    assert.equal(settings()?.accessible_name, 'Settings', 'a snapshot without the word falls back to English');
});

test('it asks the binary for a snapshot and nothing else', () => {
    enabled();

    assert.equal(Harness.running.length, 1, 'one command, not one per provider');
    const [asked] = Harness.running;
    assert.deepEqual(asked.argv.slice(0, 2), ['sh', '-c']);

    const line = asked.argv[2];
    assert.ok(
        line.startsWith('export PATH="$HOME/.local/bin'),
        'gnome-shell inherits a session PATH that often lacks the install dir',
    );
    assert.ok(line.includes("'tokengauge-waybar'"), 'the binary is named and quoted');
    assert.ok(line.includes('--json'));
    assert.ok(!line.includes('http'), 'no frontend names a provider endpoint');
});

test('the bar shows the pinned provider under the configured window', () => {
    const {indicator} = enabled();
    assert.equal(indicator._panelPercent.text, '—', 'no snapshot, no number');

    answer();

    assert.equal(indicator._panelPercent.text, '68%');
    assert.equal(
        indicator._panelPercent.style,
        `color: ${panel.theme.yellow};`,
        'the tier is the core\'s and the colour is the snapshot theme\'s',
    );
    assert.equal(indicator._panelPercent.visible, true);
});

test('the panel it draws is the panel the core resolved', () => {
    const {indicator} = enabled();
    answer();
    const box = open(indicator);

    const titles = Harness.byStyle(box, 'tokengauge-section-title').map(l => l.text);
    assert.deepEqual(
        titles,
        ['LIMITS', 'COST', 'Pin to bar'],
        'the spec\'s sections in the spec\'s order, then the chrome that is ours',
    );

    // Meters: a label, a value, a full-width bar, and the pace badge.
    const meters = Harness.byStyle(box, 'tokengauge-meter');
    assert.equal(meters.length, 2, 'one per limit window the row reported');
    const limits = panel.rows[0].panel.find(s => s.id === 'limits');
    assert.deepEqual(
        Harness.byStyle(box, 'tokengauge-meter-label').map(l => l.text),
        limits.rows.map(r => r.label),
    );
    assert.deepEqual(
        Harness.byStyle(box, 'tokengauge-meter-value').map(l => l.text),
        limits.rows.map(r => r.value),
    );
    assert.equal(Harness.byStyle(box, 'tokengauge-meter-fill').length, 2);

    // Rows: label and value on one line, no bar.
    const cost = panel.rows[0].panel.find(s => s.id === 'cost');
    const costLabels = Harness.byStyle(box, 'tokengauge-cost-label').map(l => l.text);
    for (const row of cost.rows)
        assert.ok(costLabels.includes(row.label), `${row.label} is not drawn`);
});

test('the token breakdowns draw every row, and what follows them still draws', () => {
    const withBars = JSON.parse(panelJson);
    const days = {
        id: 'tokens_by_day',
        title: 'TOKENS BY DAY',
        kind: 'bars',
        rows: [
            {label: 'Mon', value: '1.2B', suffix: '$422', fraction: 1},
            {label: 'Today', value: '223.2M', suffix: '$87.02', fraction: 0.18, emphasized: true},
        ],
    };
    withBars.rows[0].panel.push(days);

    const {indicator} = enabled();
    answer(JSON.stringify(withBars));
    const box = open(indicator);

    const titles = Harness.byStyle(box, 'tokengauge-section-title').map(l => l.text);
    assert.deepEqual(titles.slice(-2), ['TOKENS BY DAY', 'Pin to bar']);
    assert.equal(Harness.byStyle(box, 'tokengauge-bar-row').length, days.rows.length);
    assert.equal(Harness.byStyle(box, 'tokengauge-bar-fill').length, days.rows.length);
});

test('token tabs swap only the breakdown without fetching another snapshot', () => {
    const sample = JSON.parse(panelJson);
    const row = sample.rows[0];
    row.token_tabs = ['Day', 'Model', 'Device'].map((label, index) => {
        const value = 'tokens_by_' + label.toLowerCase();
        const heading = index ? 'TOKENS · THIS MONTH' : 'TOKENS · 7 DAYS';
        const rows = Array.from({length: index + 1}, () => ({label, value: '1K', fraction: 1}));
        row.panel.push({id: value, title: label, kind: 'bars', rows});
        return {value, label, heading};
    });

    const {indicator} = enabled();
    answer(JSON.stringify(sample));
    const menu = open(indicator);
    const requests = Harness.running.length;
    const bars = () => Harness.byStyle(menu, 'tokengauge-bar-row').length;
    assert.equal(bars(), 1);
    labelledTabs(menu).find(b => b.label === 'Model').click();
    assert.equal(bars(), 2);
    labelledTabs(menu).find(b => b.label === 'Device').click();
    assert.equal(bars(), 3);
    answer(JSON.stringify(sample));
    assert.equal(bars(), 3);
    assert.equal(Harness.byStyle(menu, 'tokengauge-meter').length, 2);
    assert.equal(Harness.running.length, requests);
});

test('the panel scrolls inside a share of the screen, from the top on every open', () => {
    const {indicator} = enabled();
    answer();
    const box = open(indicator);

    let scroll = box.parent;
    while (scroll && scroll.style_class !== 'tokengauge-scroll')
        scroll = scroll.parent;
    assert.ok(scroll, 'the panel is not inside a scroll view');
    // 85% of the stub's 1048px work area: a three-credential panel is taller
    // than a 1080p screen, and the shell moves a tall menu rather than shrink it.
    assert.match(scroll.style, /max-height: 891px/);

    scroll.vadjustment.value = 400;
    indicator.menu.close();
    indicator.menu.open();
    assert.equal(scroll.vadjustment.value, 0);
});

test('every header button says what it does on hover', () => {
    const {indicator} = enabled();
    answer();
    const box = open(indicator);

    const buttons = Harness.byStyle(box, 'tokengauge-icon-button');
    assert.ok(buttons.length >= 5, 'the header lost its buttons');
    for (const button of buttons) {
        button.setHover(true);
        const tip = Main.layoutManager.uiGroup.children.at(-1);
        assert.ok(
            tip?.text?.startsWith(button.accessible_name),
            `${button.accessible_name} says nothing on hover`,
        );
        button.setHover(false);
    }
});

test('device rows show the total and the count excluding cache reads', () => {
    const {indicator} = enabled();
    answer();
    indicator._onScroll(new Clutter.Event({scroll: Clutter.ScrollDirection.DOWN}));
    const box = open(indicator);
    assert.ok(Harness.byStyle(box, 'tokengauge-section-note')
        .some(l => l.text === 'Total / excluding cache reads'));
    assert.ok(Harness.byStyle(box, 'tokengauge-cost-value')
        .some(l => l.text.startsWith('2.1M / 500.0K')));
});

test('a provider with several credentials draws a group each, as the core titled them', () => {
    const {indicator} = enabled();
    answer();
    indicator._onScroll(new Clutter.Event({scroll: Clutter.ScrollDirection.DOWN}));
    const codex = panel.rows[1];
    assert.equal(indicator._selectedProviderId, codex.provider);
    const box = open(indicator);

    const titles = Harness.byStyle(box, 'tokengauge-section-title').map(l => l.text);
    const expected = codex.panel.map(s => s.title);
    assert.ok(
        codex.panel.filter(s => s.id === 'limits').length > 1,
        'the fixture no longer carries a provider with several credentials',
    );
    assert.deepEqual(titles.slice(0, expected.length), expected);
    // Every group that was asked draws its meters; the expired one draws the
    // line saying why it was not.
    const meters = codex.panel.filter(s => s.kind === 'meters').flatMap(s => s.rows);
    assert.equal(Harness.byStyle(box, 'tokengauge-meter').length, meters.length);
    const expired = codex.panel.find(s => s.kind === 'rows' && s.id === 'limits');
    assert.ok(
        Harness.byStyle(box, 'tokengauge-cost-label').some(l => l.text === expired.rows[0].label),
        'the expired credential says so',
    );
});

test('a meter carrying segments draws a split bar in place of the single fill', () => {
    const {indicator} = enabled();
    const split = JSON.parse(panelJson);
    const limits = split.rows[0].panel.find(s => s.kind === 'meters');
    limits.rows = limits.rows.slice(0, 1);
    limits.rows[0].segments = [
        {width: 0.5, fraction: 0.2, tone: 'good'},
        {width: 0.5, fraction: 0.9, tone: 'critical'},
    ];
    answer(JSON.stringify(split));
    const box = open(indicator);

    assert.equal(Harness.byStyle(box, 'tokengauge-meter-split').length, 1);
    const meters = split.rows[0].panel.filter(s => s.kind === 'meters').flatMap(s => s.rows);
    assert.equal(Harness.byStyle(box, 'tokengauge-meter-fill').length, meters.length - 1);
});

test('a section note draws on its own line under the title', () => {
    const {indicator} = enabled();
    const noted = JSON.parse(panelJson);
    const limits = noted.rows[0].panel.find(s => s.id === 'limits');
    limits.note = '1 Fable reset (nothing to reset), 1 weekly reset banked, expires in 29d 2h';
    answer(JSON.stringify(noted));
    const box = open(indicator);

    const notes = Harness.byStyle(box, 'tokengauge-section-note');
    assert.equal(notes.length, 1);
    assert.equal(notes[0].text, limits.note);
    assert.ok(notes[0].clutter_text.line_wrap, 'the note does not wrap');
});

test('a meter fill is painted rather than merely laid out', () => {
    const {indicator} = enabled();
    answer();
    const box = open(indicator);

    const [fill] = Harness.byStyle(box, 'tokengauge-meter-fill');
    assert.ok(fill, 'no fill to paint');
    fill.repaint();
    // The repaint runs with the width the popup actually gave the row, which is
    // the whole reason this is drawn instead of sized in CSS.
    assert.ok(
        Harness.flatten(box).length > 0 && fill.get_surface_size()[0] > 0,
        'the fill had no surface to paint on',
    );
});

test('hovering the bar icon says what the panel says', () => {
    const {indicator} = enabled();
    answer();

    const markup = indicator._barTooltipMarkup();
    const tip = panel.rows[0].bar_tooltip;
    assert.ok(markup.startsWith(`<b>${tip.title}</b>`), markup);
    for (const line of tip.lines)
        assert.ok(markup.includes(line.label), `${line.label} is missing from the hover`);
    assert.ok(
        markup.includes(`<span color="${panel.theme.yellow}">`),
        'a tier that is not `normal` is tinted',
    );

    // The popup carries all of this and sits directly under the button, so a
    // tooltip over it would be the same figures twice on one surface.
    indicator.menu.open();
    assert.equal(indicator._barTooltipMarkup(), '');
});

test('a provider name that carries markup cannot corrupt the hover', () => {
    const {indicator} = enabled();
    const hostile = JSON.parse(panelJson);
    hostile.rows[0].bar_tooltip.title = 'A & B <img src=x>';
    answer(JSON.stringify(hostile));

    const markup = indicator._barTooltipMarkup();
    assert.ok(markup.includes('A &amp; B &lt;img src=x&gt;'), markup);
    assert.ok(!markup.includes('<img'), 'Pango would have rendered that');
});

test('the second screen is the history the core resolved', () => {
    const {indicator} = enabled();
    answer();
    open(indicator);

    indicator._historyOpen = true;
    indicator._render();
    const box = content(indicator);

    const titles = Harness.byStyle(box, 'tokengauge-section-title').map(l => l.text);
    assert.deepEqual(titles, ['History'], 'the history replaces the panel, it does not join it');

    const ranges = labelledTabs(box).map(b => b.label);
    assert.deepEqual(ranges, panel.rows[0].history.series.map(s => s.label));

    // A machine with nothing recorded yet says so, rather than drawing an
    // empty chart that reads as a month of zero spend.
    assert.ok(
        Harness.texts(box).includes('Nothing spent in this range.'),
        Harness.texts(box).join(' | '),
    );
});

test('scroll and provider arrows navigate without moving the bar', () => {
    const {indicator} = enabled();
    answer();
    assert.equal(indicator._panelPercent.text, '68%', 'the pin leads');

    indicator._onScroll(new Clutter.Event({scroll: Clutter.ScrollDirection.DOWN}));

    assert.equal(indicator._selectedProviderId, panel.rows[1].provider);
    assert.equal(indicator._panelPercent.text, '68%');
    const menu = open(indicator);
    const arrow = name => Harness.byStyle(menu, 'tokengauge-icon-button').find(b => b.accessible_name === name);
    arrow('Next provider').click();
    assert.equal(indicator._row.provider, panel.rows[0].provider);
    arrow('Previous provider').click();
    assert.equal(indicator._row.provider, panel.rows[1].provider);
    assert.equal(indicator._panelPercent.text, '68%');
    const fewer = JSON.parse(panelJson);
    fewer.rows = [panel.rows[1]];
    fewer.enabled = ['codex'];
    answer(JSON.stringify(fewer));
    assert.equal(arrow('Next provider'), undefined);
    assert.equal(indicator._panelPercent.text, `${panel.rows[1].bar.percent}%`);
});

test('a click runs the flag and the read in one subprocess', () => {
    const {indicator} = enabled();
    answer();
    open(indicator);

    Harness.reset();
    const pin = labelledTabs(content(indicator)).find(b => b.label === 'Claude');
    assert.ok(pin, 'no pin button for the provider the panel is showing');
    pin.click();

    const asked = Harness.find('--set-primary');
    assert.ok(asked, 'repinning ran no command');
    const line = asked.argv[2];
    assert.ok(line.includes("--set-primary 'claude'"), line);
    assert.ok(
        line.indexOf('--json') > line.indexOf('--set-primary'),
        'the read must be chained behind the write, or the panel renders stale',
    );
    assert.ok(line.includes('&&'), 'and only if the write succeeded');
});

test('middle click refreshes without opening the menu', () => {
    const {indicator} = enabled();
    answer();
    Harness.reset();

    const handled = indicator.vfunc_event(
        new Clutter.Event({type: Clutter.EventType.BUTTON_PRESS, button: Clutter.BUTTON_MIDDLE}),
    );

    assert.equal(handled, Clutter.EVENT_STOP, 'the shell would have opened the menu too');
    assert.ok(Harness.find('--refresh'), 'nothing was refreshed');
    assert.equal(indicator.menu.isOpen, false);
});

test('output that is not a snapshot is reported, not drawn', () => {
    const {indicator} = enabled();
    answer();
    open(indicator);
    const good = Harness.byStyle(content(indicator), 'tokengauge-meter-value').map(l => l.text);

    indicator._reload();
    answer('not json at all');

    assert.ok(indicator._lastError.startsWith('parse error:'), indicator._lastError);
    assert.deepEqual(
        Harness.byStyle(content(indicator), 'tokengauge-meter-value').map(l => l.text),
        good,
        'the last good figures must stay on screen',
    );
    assert.ok(Harness.byStyle(content(indicator), 'tokengauge-error').length > 0);
});

test('a command that fails reports its stderr', () => {
    const {indicator} = enabled();
    answer('', 'tokengauge-waybar: not found\n', 127);
    assert.equal(indicator._lastError, 'tokengauge-waybar: not found');
});

test('it watches the revision file the binary rewrites', () => {
    const {indicator} = enabled();
    answer();

    assert.equal(indicator._revisionFile, panel.revision_file);
    const [monitor] = Harness.monitors;
    assert.ok(monitor, 'nothing is watching, so another frontend\'s fetch lands on the next poll');

    // One in-place rewrite raises more than one event; they coalesce into a
    // single re-read rather than one subprocess each.
    Harness.reset();
    monitor.changed();
    monitor.changed();
    monitor.changed();
    assert.equal(Harness.running.length, 0, 'the re-read is behind a settle timer');
    Harness.fireTimeouts();
    assert.equal(Harness.running.length, 1, 'three events, one re-read');
});

test('an open menu re-renders on a short cycle that asks no provider anything', () => {
    const {indicator} = enabled();
    answer();
    Harness.reset();

    indicator.menu.open();

    // Opening re-reads at once, and arms the cycle that keeps the countdowns
    // moving: a reset time is measured at render, so a menu left open would
    // otherwise keep the countdown it opened with.
    assert.equal(Harness.running.length, 1);
    answer();
    const armed = [...Harness.timeouts.values()].map(t => t.intervalMs);
    assert.ok(armed.includes(30000), `no 30s render cycle: ${armed}`);
});

test('polls and revision events leave a pending overview write in charge', () => {
    const {indicator} = enabled();
    answer();
    open(indicator);
    answer();
    indicator._setOverview(true);
    const save = Harness.find('overview=true');
    const before = Harness.running.length;
    Harness.monitors[0].changed();
    Harness.fireTimeouts();
    assert.equal(Harness.running.length, before);
    assert.equal(indicator._pendingOverview, true);
    indicator._action('--set-primary', 'codex');
    assert.equal(Harness.find('--set-primary'), null);
    const sample = JSON.parse(panelJson);
    sample.panel_options.overview = true;
    save.answer(JSON.stringify(sample));
    assert.equal(indicator._pendingOverview, null);
    assert.equal(indicator._overview(), true);
    sample.primary = 'codex';
    Harness.find('--set-primary').answer(JSON.stringify(sample));
    assert.equal(indicator._overview(), true);
    assert.equal(indicator._snapshot.primary, 'codex');
});

test('a refresh in flight is not cancelled by a poll', () => {
    const {indicator} = enabled();
    answer();

    indicator._applyUpdate();
    assert.equal(indicator._updating, true);
    const inflight = Harness.find('--update');
    assert.ok(inflight);

    // The poll would cancel the in-flight read and strand the button on
    // "Updating…" until the next tick.
    Harness.fireTimeouts();
    assert.equal(indicator._updating, true, 'a poll disarmed an update in flight');

    inflight.answer(panelJson, '', 0);
    assert.equal(indicator._updating, false);
});

test('disabling puts back everything it took', () => {
    const {extension, indicator} = enabled();
    answer();
    indicator.menu.open();
    assert.ok(Harness.timeouts.size > 0);
    assert.ok(Harness.monitors.length > 0);

    extension.disable();

    assert.equal(extension._indicator, null);
    assert.equal(Harness.timeouts.size, 0, 'a timeout left armed fires into a destroyed indicator');
    assert.ok(Harness.monitors.every(m => m.cancelled), 'a file monitor outlived the extension');
});

test('the remuda button shows only while remuda serves, and opens it through the binary', () => {
    const remudaButton = indicator => Harness.byStyle(content(indicator), 'tokengauge-icon-button')
        .find(b => b.accessible_name === 'Open remuda');

    const {indicator} = enabled();
    answer();
    open(indicator);
    assert.equal(panel.remuda.serving, false, 'the recording machine serves no remuda');
    assert.equal(remudaButton(indicator), undefined);

    const serving = JSON.parse(panelJson);
    serving.remuda = {serving: true, version: '0.5.0'};
    indicator._reload();
    answer(JSON.stringify(serving));
    const button = remudaButton(indicator);
    assert.ok(button, 'no remuda button while remuda serves');

    button.click();
    assert.equal(Harness.find('--open=remuda'), null, 'the first tap reveals an invisible action');
    button.click();
    const asked = Harness.find('--open=remuda');
    assert.ok(asked, 'the button ran no command');
    assert.ok(!asked.argv[2].includes('serve.url'), asked.argv[2]);
    assert.equal(asked.argv[2].includes('--open=remuda-add'), false, asked.argv[2]);
});

test('the add-account button shows only while remuda serves, and leaves the rest to remuda', () => {
    const addButton = indicator => Harness.byStyle(content(indicator), 'tokengauge-icon-button')
        .find(b => b.accessible_name === 'Add an account in remuda');

    const {indicator} = enabled();
    answer();
    open(indicator);
    assert.equal(addButton(indicator), undefined);

    const serving = JSON.parse(panelJson);
    serving.remuda = {serving: true, version: '0.5.0'};
    indicator._reload();
    answer(JSON.stringify(serving));
    const button = addButton(indicator);
    assert.ok(button, 'no add-account button while remuda serves');

    button.click();
    assert.equal(Harness.find('--open=remuda-add'), null);
    button.click();
    assert.ok(Harness.find('--open=remuda-add'), 'the button ran no command');
});

test('recorded logos, limits and provider details follow the selection and keep the pin', t => {
    t.mock.method(Gio.File.prototype, 'query_exists', () => true);
    const {indicator} = enabled();
    const data = JSON.parse(panelJson);
    data.panel_options.overview = true;
    for (const row of data.rows)
        row.icon_svg = `/fixture/${row.id}.svg`;
    const body = JSON.stringify(data);
    answer(body);
    const menu = open(indicator);
    answer(body);
    const summaries = Harness.byStyle(menu, 'tokengauge-summary');
    const hasLogo = (view, row) => Harness.flatten(view).some(v => v.gicon?.file?.path === row.icon_svg);
    assert.equal(summaries.length, data.rows.length);
    for (const [index, row] of data.rows.entries()) {
        const view = summaries[index];
        assert.ok(hasLogo(view, row), row.label);
        const text = Harness.texts(view).join(' ');
        assert.ok(text.includes(row.label), text);
        view.setHover(true);
        for (const line of row.overview) {
            assert.ok(text.includes(line.label) && text.includes(line.value), text);
            assert.ok(Harness.byStyle(view, 'tokengauge-meter-value')
                .some(v => v.text === line.value && v.opacity === 255));
        }
    }
    summaries[1].children[0].children[0].click();
    assert.equal(indicator._row.provider, 'Codex');
    assert.ok(hasLogo(menu, data.rows[1]));
    const details = row => {
        const text = Harness.texts(menu).join(' ');
        for (const section of row.panel) {
            for (const line of section.rows) {
                for (const value of [line.label, line.value, line.suffix])
                    assert.ok(text.includes(value), value);
            }
        }
    };
    details(data.rows[1]);
    assert.equal(indicator._panelPercent.text, '68%');
    Harness.byStyle(menu, 'tokengauge-icon-button').find(b => b.accessible_name === 'Previous provider').click();
    assert.equal(indicator._row.provider, 'Claude');
    assert.ok(hasLogo(menu, data.rows[0]));
    details(data.rows[0]);
    assert.equal(indicator._panelPercent.text, '68%');
});

test('overview reveals quiet limits by zone and launches the chosen provider', () => {
    const {indicator} = enabled();
    const sample = JSON.parse(panelJson);
    sample.panel_options.overview = true;
    const row = sample.rows[1];
    row.can_launch = true;
    row.overview = [{label: 'Weekly', value: '38%', tone: 'good', fraction: .38, marker: .5, reset: '1d', tooltip: 'Weekly · 38% used\nEven pace (tick) · 50%'}];
    const body = JSON.stringify(sample);
    answer(body);
    const menu = open(indicator);
    answer(body);
    const summaries = Harness.byStyle(menu, 'tokengauge-summary');
    assert.equal(summaries.length, sample.rows.length);
    assert.equal(Harness.byStyle(menu, 'tokengauge-section').length, 0);
    const area = summaries[1];
    const value = Harness.byStyle(area, 'tokengauge-meter-value')[0];
    assert.equal(value.opacity, 0);
    area.hover = true;
    area.emit('notify::hover');
    assert.equal(value.opacity, 255);
    const meter = area.children[1];
    meter.setHover(true);
    assert.equal(Main.layoutManager.uiGroup.children.at(-1)?.text, row.overview[0].tooltip);
    meter.setHover(false);
    Harness.byStyle(area, 'tokengauge-icon-button').find(b => b.child?.icon_name === 'utilities-terminal-symbolic').click();
    assert.ok(Harness.find('--launch').argv[2].includes(`--launch '${row.provider}'`));
    answer(body);
    Harness.byStyle(menu, 'tokengauge-summary')[1].children[0].children[0].click();
    assert.equal(indicator._selectedProviderId, row.provider);
    const saving = Harness.find('overview=false');
    assert.ok(saving);
    assert.equal(Harness.byStyle(menu, 'tokengauge-summary').length, 0);
    indicator._setOverview(true);
    assert.equal(Harness.byStyle(menu, 'tokengauge-summary').length, sample.rows.length);
    saving.answer(panelJson);
    assert.equal(indicator._overview(), true);
    Harness.find('overview=true').answer(body);
    assert.equal(indicator._pendingOverview, null);
    indicator._setOverview(false);
    Harness.find('overview=false').answer('', 'read-only', 1);
    assert.equal(indicator._overview(), true);
    assert.equal(indicator._lastError, 'read-only');
});

test('Local has a launcher and token total, and overview hover never takes the bar', () => {
    const {indicator} = enabled();
    const snapshot = JSON.parse(panelJson);
    snapshot.panel_options.overview = true;
    snapshot.primary = 'grok';
    snapshot.highest_provider = 'Codex';
    snapshot.errors = [{provider: 'antigravity', display: 'Antigravity not signed in'}];
    snapshot.rows[0].overview = [{label: 'Weekly', fraction: .95, tone: 'critical', value: '95%', reset: '1d'}];
    snapshot.rows.push({...snapshot.rows[0], provider: 'Local', label: 'Local', can_launch: true,
        bar: {percent: null, tone: 'dim'}, overview: [{fraction: null, tone: 'normal',
            label: 'Self-hosted tokens this month', value: '1.2K'}]});
    answer(JSON.stringify(snapshot));
    const menu = open(indicator);
    const summaries = Harness.byStyle(menu, 'tokengauge-summary');
    const critical = Harness.byStyle(summaries[0], 'tokengauge-meter-value')[0];
    assert.notEqual(critical.opacity, 0);
    assert.ok(Harness.texts(menu).includes('Antigravity not signed in'));
    assert.ok(Harness.texts(summaries[2]).includes('1.2K'));
    summaries[2].setHover(true);
    assert.equal(indicator._panelPercent.text, '44%');
    Harness.byStyle(summaries[2], 'tokengauge-icon-button')
        .find(b => b.child?.icon_name === 'utilities-terminal-symbolic').click();
    assert.ok(Harness.find('--launch').argv[2].includes("--launch 'Local'"));
    indicator._snapshot.enabled.push('grok');
    assert.equal(indicator._barIndex, -1);
});

test('a saved view survives unreadable or stale snapshots and queued pins run in order', () => {
    const {indicator} = enabled();
    answer();
    indicator._setOverview(true);
    indicator._action('--set-primary', 'claude');
    indicator._action('--set-primary', 'codex');
    Harness.find('overview=true').answer('bad json');
    assert.equal(indicator._overview(), true);
    assert.match(indicator._lastError, /parse error/);
    const first = Harness.find('--set-primary');
    assert.match(first.argv[2], /--set-primary 'claude'/);
    first.answer(panelJson);
    assert.equal(indicator._overview(), true);
    const last = Harness.find('--set-primary');
    assert.match(last.argv[2], /--set-primary 'codex'/);
    const sample = JSON.parse(panelJson);
    sample.panel_options.overview = true;
    sample.primary = 'codex';
    last.answer(JSON.stringify(sample));
    assert.equal(indicator._savedOverview, null);
    assert.equal(indicator._snapshot.primary, 'codex');
});

function withOpencode(primary) {
    const snapshot = JSON.parse(panelJson);
    snapshot.panel_options.overview = true;
    snapshot.enabled.push('opencode');
    snapshot.primary = primary;
    snapshot.rows.push({...snapshot.rows[0], provider: 'opencode Go', id: 'opencode', label: 'opencode Go',
        bar: {percent: 42, tone: 'normal'}});
    return JSON.stringify(snapshot);
}

function star(summary) {
    return Harness.byStyle(summary, 'tokengauge-icon-button')
        .find(b => b.child?.icon_name?.endsWith('starred-symbolic'));
}

test('the pin matches a row by its id, not its display label', () => {
    const {indicator} = enabled();
    answer(withOpencode('opencode'));
    assert.equal(indicator._barIndex, 2);
    assert.equal(indicator._panelPercent.text, '42%');
    const summaries = Harness.byStyle(open(indicator), 'tokengauge-summary');
    assert.equal(star(summaries[2]).child.icon_name, 'starred-symbolic');
});

test('the star pins a row by its id', () => {
    const {indicator} = enabled();
    answer(withOpencode(null));
    const summaries = Harness.byStyle(open(indicator), 'tokengauge-summary');
    summaries[2].setHover(true);
    star(summaries[2]).click();
    assert.match(Harness.find('--set-primary').argv[2], /--set-primary 'opencode'/);
});
