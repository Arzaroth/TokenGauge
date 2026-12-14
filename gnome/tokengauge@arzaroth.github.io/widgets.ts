// The drawing helpers: everything that builds a widget and nothing that knows
// what a snapshot is.
//
// They are here rather than in `extension.ts` because they are the only part
// of this frontend that is pure enough to hold to a value - a clamp, a gap, a
// placement - and a function no test can import is a function no test checks.

import Clutter from 'gi://Clutter';
import GObject from 'gi://GObject';
import St from 'gi://St';

import * as Main from 'resource:///org/gnome/shell/ui/main.js';

import type * as Panel from './panel.js';

// St.BoxLayout.vertical was replaced by the Clutter orientation property in
// GNOME 48; both spellings have to work across the supported shell versions,
// and only the newer one is in the typings this builds against.
export function box(
    vertical: boolean,
    props: Partial<St.BoxLayout.ConstructorProps> = {},
    Kind: new (props: Partial<St.BoxLayout.ConstructorProps>) => St.BoxLayout = St.BoxLayout,
): St.BoxLayout {
    const b = new Kind(props);
    if ('orientation' in b)
        b.orientation = vertical ? Clutter.Orientation.VERTICAL : Clutter.Orientation.HORIZONTAL;
    else
        (b as unknown as {vertical: boolean}).vertical = vertical;
    return b;
}

type Loose = Record<string, any>;

// GNOME 45's St.BoxLayout is itself the viewport a scroll view moves, and it
// lays its children out at their minimum height whenever that fits. A wrapping
// label's minimum is one short line, so the panel's rows were drawn on top of
// each other instead of scrolled. A box that asks for its natural height as
// its minimum, inside a plain one the scroll view moves, gets the full height.
class NaturalHeight extends St.BoxLayout {
    static {GObject.registerClass(this);}

    override vfunc_get_preferred_height(forWidth: number): [number, number] {
        const [, natural] = super.vfunc_get_preferred_height(forWidth);
        return [natural, natural];
    }
}

// St.ScrollView took its content through add_actor until GNOME 46 turned it
// into a property, and only gained an adjustment of its own in that release.
// A GNOME 45 ScrollView is an St.Bin and so has a `child` too, but setting it
// skips the hook that wires the scrollbars: the popup drew empty there.
export function scrollView(child: Clutter.Actor, props: Partial<St.ScrollView.ConstructorProps> = {}): St.ScrollView {
    const view = new St.ScrollView({
        hscrollbar_policy: St.PolicyType.NEVER,
        vscrollbar_policy: St.PolicyType.AUTOMATIC,
        ...props,
    });
    const natural = box(true, {x_expand: true}, NaturalHeight);
    natural.add_child(child);
    const viewport = box(true, {x_expand: true});
    viewport.add_child(natural);
    const loose = view as unknown as Loose;
    if (typeof loose.add_actor === 'function')
        loose.add_actor(viewport);
    else
        loose.child = viewport;
    return view;
}

export function verticalAdjustment(view: St.ScrollView): St.Adjustment {
    const loose = view as unknown as Loose;
    return 'vadjustment' in loose ? loose.vadjustment : loose.vscroll.adjustment;
}

// The shell keeps a tall menu on screen by moving it, never by shrinking it,
// and nothing hands a menu a height budget. This is the budget: a share of the
// work area the popup opens on, in the CSS pixels `max-height` is read in.
export function scrollLimit(workAreaHeight: number, scaleFactor: number): number {
    return Math.max(200, Math.round(workAreaHeight * 0.85 / Math.max(1, scaleFactor)));
}

export function label(text: string, styleClass: string, style?: string): St.Label {
    const l = new St.Label({text, style_class: styleClass});
    if (style)
        l.style = style;
    l.clutter_text.line_wrap = true;
    return l;
}

export function spacer(): St.Widget {
    return new St.Widget({x_expand: true});
}

// A fill sized in CSS lands wherever the layout puts it, and one sized from a
// `notify::width` handler is a frame behind the allocation it tracks. Draw it
// instead: the repaint runs with the width the popup actually gave the row.
export function barFill(
    fraction: number | null, radius: number, styleClass: string, style?: string, marker?: number | null,
): St.DrawingArea {
    const clamped = Math.max(0, Math.min(1, Number(fraction) || 0));
    const area = new St.DrawingArea({
        style_class: styleClass,
        x_expand: true,
        y_expand: true,
        x_align: Clutter.ActorAlign.FILL,
        y_align: Clutter.ActorAlign.FILL,
    });
    if (style)
        area.style = style;
    area.connect('repaint', () => {
        const [width, height] = area.get_surface_size();
        const w = Math.round(width * clamped);
        if (height <= 0 || width <= 0)
            return;
        const r = Math.min(radius, w / 2, height / 2);
        const cr = area.get_context();
        cr.newSubPath();
        cr.arc(w - r, r, r, -Math.PI / 2, 0);
        cr.arc(w - r, height - r, r, 0, Math.PI / 2);
        cr.arc(r, height - r, r, Math.PI / 2, Math.PI);
        cr.arc(r, r, r, Math.PI, 1.5 * Math.PI);
        cr.closePath();
        // GNOME 45 has no `cr.setSourceColor`; the components are 8-bit on
        // every shell the extension supports.
        const c = area.get_theme_node().get_foreground_color();
        cr.setSourceRGBA(c.red / 255, c.green / 255, c.blue / 255, c.alpha / 255);
        cr.fill();
        if (marker !== null && marker !== undefined) {
            cr.rectangle(Math.round(marker * (width - 2)), 0, 2, height);
            cr.setSourceRGBA(1, 1, 1, 0.9);
            cr.fill();
        }
        cr.$dispose();
    });
    return area;
}

/// Where each segment of a split bar lands across `width`: its stretch, and how
/// much of that stretch is filled. Gaps come out of the segments, not the ends.
export function segmentSpans(
    segments: Panel.Segment[], width: number, gap: number,
): {x: number; w: number; filled: number}[] {
    const usable = Math.max(0, width - gap * Math.max(0, segments.length - 1));
    const spans = [];
    let x = 0;
    for (const seg of segments) {
        const w = usable * Math.max(0, Math.min(1, Number(seg.width) || 0));
        const filled = w * Math.max(0, Math.min(1, Number(seg.fraction) || 0));
        spans.push({x, w, filled});
        x += w + gap;
    }
    return spans;
}

// A split bar: one stretch per credential, each its own track, filled in its
// own tier. Drawn whole, because the stretches are shares of the width the
// popup gives the row and only the repaint knows that width.
export function splitBar(
    segments: Panel.Segment[], colorOf: (tone: Panel.Tone) => string,
    trackRgba: [number, number, number, number],
): St.DrawingArea {
    const area = new St.DrawingArea({
        style_class: 'tokengauge-meter-split',
        x_expand: true,
    });
    area.connect('repaint', () => {
        const [width, height] = area.get_surface_size();
        if (width <= 0 || height <= 0)
            return;
        const cr = area.get_context();
        const spans = segmentSpans(segments, width, 3);
        spans.forEach((span, i) => {
            cr.setSourceRGBA(...trackRgba);
            cr.rectangle(span.x, 0, span.w, height);
            cr.fill();
            if (span.filled > 0) {
                cr.setSourceRGBA(...hexToRgb(colorOf(segments[i].tone)), 1);
                cr.rectangle(span.x, 0, span.filled, height);
                cr.fill();
            }
        });
        cr.$dispose();
    });
    return area;
}

// Cairo wants components and the snapshot's theme carries hex strings.
export function hexToRgb(hex: string): [number, number, number] {
    const m = /^#?([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})$/i.exec(String(hex || ''));
    if (!m)
        return [1, 1, 1];
    return [parseInt(m[1], 16) / 255, parseInt(m[2], 16) / 255, parseInt(m[3], 16) / 255];
}

// The history chart. Drawn rather than laid out for the same reason `barFill`
// is: the repaint runs with the width the popup actually gave the row, and a
// chart sized from a `notify::width` handler is a frame behind its allocation.
export function historyChart(
    points: Panel.HistoryPoint[],
    colorFor: (point: Panel.HistoryPoint) => string,
    height: number,
): St.DrawingArea {
    const area = new St.DrawingArea({
        style_class: 'tokengauge-history-chart',
        x_expand: true,
        height,
    });
    area.connect('repaint', () => {
        const [width, h] = area.get_surface_size();
        const n = points.length;
        if (n === 0 || width <= 0 || h <= 0)
            return;
        // Wide steps get a gap between them; ninety days of bars have none to
        // spare.
        const gap = n <= 12 ? 2 : (n <= 31 ? 1 : 0);
        const w = Math.max(1, (width - gap * (n - 1)) / n);
        const cr = area.get_context();
        points.forEach((point, i) => {
            const fraction = Math.max(0, Math.min(1, Number(point.fraction) || 0));
            // A floor of one pixel: a step that spent a little must never draw
            // as a step that spent nothing.
            const barHeight = fraction > 0 ? Math.max(1, fraction * h) : 0;
            if (barHeight <= 0)
                return;
            const [r, g, b] = hexToRgb(colorFor(point));
            // The step in progress is short because it is not over, so it is
            // drawn as unfinished rather than as a fall.
            cr.setSourceRGBA(r, g, b, point.partial ? 0.45 : 1);
            cr.rectangle(i * (w + gap), h - barHeight, w, barHeight);
            cr.fill();
        });
        cr.$dispose();
    });
    return area;
}

// St has no tooltip of its own, and the panel spec fills `tooltip` for every
// row whose line is an abbreviation of what it carries: a day's exact tokens,
// a model's split by device, the whole sync sentence behind its badge. The
// label goes in the shell's own layer so the popup cannot clip it.
export function attachTooltip<T extends St.Widget>(
    actor: T, text: string | (() => string), markup = false,
): T {
    // A row's tooltip is fixed for the life of the label that carries it, but
    // the panel button outlives every snapshot - so a function is resolved on
    // each hover rather than once here.
    const resolve = typeof text === 'function' ? text : () => text;
    if (typeof text !== 'function' && !text)
        return actor;
    actor.reactive = true;
    actor.track_hover = true;
    let tip: St.Label | null = null;
    const hide = () => {
        if (tip) {
            tip.destroy();
            tip = null;
        }
    };
    actor.connect('notify::hover', () => {
        hide();
        if (!actor.hover)
            return;
        const body = resolve();
        if (!body)
            return;
        tip = new St.Label({style_class: 'tokengauge-tooltip'});
        if (markup)
            tip.clutter_text.set_markup(body);
        else
            tip.text = body;
        tip.clutter_text.line_wrap = true;
        Main.layoutManager.uiGroup.add_child(tip);
        const [x, y] = actor.get_transformed_position();
        const right = global.stage.width - tip.get_width() - 4;
        // Above the row, unless that leaves the stage: the first rows of the
        // popup sit close enough to the top panel for it to.
        const above = y - tip.get_height() - 6;
        tip.set_position(
            Math.round(Math.max(4, Math.min(x, right))),
            Math.round(above >= 4 ? above : y + actor.get_height() + 6));
    });
    actor.connect('destroy', hide);
    return actor;
}
