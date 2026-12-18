// The snapshot `tokengauge --json` returns, as this side reads it.
//
// The binary decides what the panel contains; these are the shapes it arrives
// in. Written out by hand rather than generated, because the other side of
// this contract is a Rust struct - which is also why the fields are named
// exactly as the JSON names them, and why only the fields this frontend reads
// are declared.

/// A semantic tier, not a colour. `_toneColor` maps it onto the shell theme.
export type Tone = 'normal' | 'dim' | 'good' | 'warn' | 'critical';

/// How a section's rows are drawn. One builder per kind; adding a kind here is
/// the compiler's way of asking for the builder that goes with it.
export type SectionKind = 'meters' | 'bars' | 'rows';

/// One credential's stretch of a split bar.
export interface Segment {
    /// Share of the bar's width, 0 to 1. A row's segments add up to 1.
    width: number;
    /// How much of its own stretch the segment fills, 0 to 1.
    fraction: number;
    tone: Tone;
}

export interface SectionRow {
    label: string;
    value: string;
    suffix: string;
    badge: string;
    badge_tone: Tone;
    footnote: string;
    /// Bar fill, 0 to 1. Null draws no bar.
    fraction: number | null;
    /// The bar split into one segment per credential. Empty draws `fraction`
    /// as one bar. Absent from a binary older than split bars.
    segments?: Segment[];
    tone: Tone;
    emphasized: boolean;
    tooltip: string;
}

export interface TokenTab {
    value: string;
    label: string;
    heading: string;
}

export interface Section {
    id: string;
    title: string;
    kind: SectionKind;
    rows: SectionRow[];
    /// A dim line under the title: a credential's banked resets. Absent when
    /// there is none, and from a binary older than the field.
    note?: string;
}

export interface HistoryPoint {
    key: string;
    label: string;
    full_label: string;
    usd: string;
    tokens: string;
    fraction: number;
    /// The step still in progress: short because it is not over, not because
    /// spend collapsed.
    partial: boolean;
    tone: Tone;
}

export interface HistorySeries {
    id: string;
    label: string;
    points: HistoryPoint[];
    total_usd: string;
    total_tokens: string;
    average_usd: string;
    token_summary?: string;
    empty: boolean;
}

export interface HistoryPanel {
    series: HistorySeries[];
    covers: string;
    notes: string[];
}

export interface BarTooltipLine {
    label: string;
    value: string;
    tone: Tone;
}

export interface BarTooltip {
    title: string;
    lines: BarTooltipLine[];
}

/// The headline number and its tier, resolved by the core under the configured
/// window. This frontend used to pick the window and own the tier boundaries.
export interface Bar {
    percent: number | null;
    tone: Tone;
}

export interface Theme {
    dim: string;
    separator: string;
    green: string;
    yellow: string;
    red: string;
    neutral: string;
}

export interface FetchError {
    display?: string;
    provider: string;
    message: string;
    raw: string;
}

export interface UpdateStatus {
    current: string;
    latest: string | null;
    available: boolean;
    /** The package manager a packaged binary upgrades through; empty when
     * `--update` may replace it. Only present while `available`. */
    upgraded_by?: string;
}

export interface Row {
    overview?: Array<{
        label: string;
        value: string;
        tone: Tone;
        fraction: number | null;
        marker: number | null;
        tooltip?: string;
        reset: string;
    }>;
    can_launch?: boolean;
    provider: string;
    id?: string;
    label: string;
    glyph: string;
    color: string;
    icon_svg: string | null;
    plan_label: string | null;
    source: string | null;
    stale: boolean;
    updated: string | null;
    bar: Bar;
    panel: Section[];
    token_tabs?: TokenTab[];
    history: HistoryPanel;
    refresh_hint: string;
    bar_tooltip: BarTooltip;
}

export interface Remuda {
    serving: boolean;
    version: string | null;
}

export type PlansTotal = 'weighted' | 'absolute';

/// The `[panel]` options the binary drew the panel with, for the settings that
/// flip them to read back.
let strings: Record<string, string> = {};

export function setStrings(next: Record<string, string> | undefined): void {
    strings = next ?? {};
}

export function translate(english: string): string {
    return strings[english] ?? english;
}

export type Language = 'auto' | 'en' | 'fr';

export interface PanelOptions {
    overview: boolean;
    active_credential_only: boolean;
    plans_total: PlansTotal;
    split_bars: boolean;
    language: Language;
}

export const DEFAULT_PANEL_OPTIONS: PanelOptions = {
    overview: false,
    active_credential_only: false,
    plans_total: 'weighted',
    split_bars: true,
    language: 'auto',
};

/// A provider a settings pane can switch on, named as the core names it.
export interface CatalogEntry {
    id: string;
    label: string;
}

export interface Snapshot {
    strings?: Record<string, string>;
    version: string;
    rows: Row[];
    errors: FetchError[];
    enabled: string[];
    providers: string[];
    /// Absent from a binary older than the provider catalog.
    provider_catalog?: CatalogEntry[];
    primary: string | null;
    highest_provider?: string | null;
    window: string;
    theme: Partial<Theme>;
    update: UpdateStatus | null;
    /// Absent from a binary older than the remuda button.
    remuda?: Remuda;
    /// Absent from a binary older than the `[panel]` options.
    panel_options?: PanelOptions;
    /// The few bytes the binary rewrites after every fetch. Watching it is what
    /// makes another frontend's fetch land here at once instead of on the next
    /// poll.
    revision_file: string;
}

/// The fallback palette, for a snapshot that has not arrived yet or one from a
/// binary too old to carry a theme.
export const FALLBACK_THEME: Theme = {
    dim: '#6c7086',
    separator: '#45475a',
    green: '#a6e3a1',
    yellow: '#f9e2af',
    red: '#f38ba8',
    neutral: '#cdd6f4',
};

/// An empty snapshot, for the moment before the first answer arrives.
export function rowId(row: Row): string {
    return (row.id || row.provider).toLowerCase();
}

export function emptySnapshot(): Snapshot {
    return {
        version: '',
        rows: [],
        errors: [],
        enabled: [],
        providers: [],
        primary: '',
        window: '',
        theme: {},
        update: null,
        revision_file: '',
    };
}
