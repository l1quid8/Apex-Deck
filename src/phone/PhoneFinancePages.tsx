// The two full pages behind the Finance Overview cards: Net worth and Spending
// (mockups/finance-charts-v1, boards 02 and 03). PhoneFinance works out the data; these draw it.
import { useEffect, useRef, useState, type KeyboardEvent, type PointerEvent } from "react";
import {
  compareSpend,
  formatAxisMoney,
  NET_WORTH_RANGES,
  netWorthRangeEnabled,
  netWorthRangeStart,
  niceScale,
  type MonthSpendSeries,
  type NetWorthNow,
  type NetWorthRangeKey,
} from "../financeCharts";
import {
  accountTitleWithMask,
  financeAccountGroup,
  formatFinanceMoney,
  formatFinanceMonth,
  formatShortIsoDate,
  isOwedAccount,
  MASKED_AMOUNT,
} from "../moreDataStore";
import type { FinanceAccount, FinanceCategorySpend, FinanceNetWorthDay } from "../types";
import { ChevronDown, ChevronLeft, ChevronRight } from "./icons";

export const FINANCE_CATEGORY_COLORS = ["var(--mint)", "var(--brand-cyan)", "var(--amber)", "#c9d1d9"];
export const financeCategoryColor = (idx: number) => FINANCE_CATEGORY_COLORS[idx] ?? "var(--muted)";

/** A minus sign, not a hyphen, in front of money that is owed. */
export function formatOwed(amount: number, currency: string, showBalances: boolean): string {
  if (!showBalances) return MASKED_AMOUNT;
  return amount > 0 ? `−${formatFinanceMoney(amount, currency, true)}` : formatFinanceMoney(Math.abs(amount), currency, true);
}

/** `+$300.33 (+1.14%)`, or just the dollars when there is no sensible percentage. */
export function formatChange(change: number, from: number, currency: string): string {
  const sign = change < 0 ? "−" : "+";
  const money = `${sign}${formatFinanceMoney(Math.abs(change), currency, true)}`;
  if (!(Math.abs(from) > 0)) return money;
  return `${money} (${sign}${Math.abs((change / Math.abs(from)) * 100).toFixed(2)}%)`;
}

const monthName = (month: string) => formatFinanceMonth(month).split(" ")[0];
const shortMonth = (month: string) => formatShortIsoDate(`${month}-01`).split(" ")[0];

const PAD = { left: 6, right: 8, top: 10, bottom: 8 };

/** The plot's real pixel size, so the chart is drawn 1:1 and text never stretches. */
function usePlotSize(fallbackHeight: number) {
  const ref = useRef<HTMLDivElement>(null);
  const [size, setSize] = useState({ width: 300, height: fallbackHeight });
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const measure = () => {
      const width = el.clientWidth;
      const height = el.clientHeight;
      if (width > 0 && height > 0) setSize((cur) => (cur.width === width && cur.height === height ? cur : { width, height }));
    };
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    return () => observer.disconnect();
  }, []);
  return { ref, ...size };
}

/** Drag or tap anywhere on the plot, or use the arrow keys, to move the marker. */
function useScrub({
  value,
  min,
  max,
  width,
  onSelect,
}: {
  value: number;
  min: number;
  max: number;
  width: number;
  onSelect: (next: number) => void;
}) {
  const activePointer = useRef<number | null>(null);
  const clamp = (next: number) => Math.max(min, Math.min(max, next));
  const scrub = (event: PointerEvent<HTMLDivElement>) => {
    const rect = event.currentTarget.getBoundingClientRect();
    if (!(rect.width > 0) || max === min) return;
    const chartX = ((event.clientX - rect.left) * width) / rect.width;
    onSelect(clamp(min + Math.round(((chartX - PAD.left) * (max - min)) / (width - PAD.left - PAD.right))));
  };
  return {
    onPointerDown: (event: PointerEvent<HTMLDivElement>) => {
      if (event.button !== 0 || activePointer.current !== null) return;
      event.currentTarget.focus({ preventScroll: true });
      activePointer.current = event.pointerId;
      try {
        event.currentTarget.setPointerCapture(event.pointerId);
      } catch {
        /* a pointer that is already gone cannot be captured; the tap still counts */
      }
      scrub(event);
    },
    onPointerMove: (event: PointerEvent<HTMLDivElement>) => {
      if (event.pointerId === activePointer.current) scrub(event);
    },
    onPointerUp: (event: PointerEvent<HTMLDivElement>) => {
      if (event.pointerId === activePointer.current) activePointer.current = null;
    },
    onPointerCancel: (event: PointerEvent<HTMLDivElement>) => {
      if (event.pointerId === activePointer.current) activePointer.current = null;
    },
    onLostPointerCapture: () => {
      activePointer.current = null;
    },
    onKeyDown: (event: KeyboardEvent<HTMLDivElement>) => {
      const targets: Record<string, number> = {
        ArrowLeft: value - 1,
        ArrowDown: value - 1,
        ArrowRight: value + 1,
        ArrowUp: value + 1,
        PageDown: value - 7,
        PageUp: value + 7,
        Home: min,
        End: max,
      };
      if (!Object.hasOwn(targets, event.key)) return;
      event.preventDefault();
      onSelect(clamp(targets[event.key]));
    },
  };
}

function GridLines({ ticks, y, width }: { ticks: number[]; y: (value: number) => number; width: number }) {
  return (
    <g className="ph-fin-grid">
      {ticks.map((tick) => (
        <line key={tick} x1={0} x2={width} y1={y(tick)} y2={y(tick)} />
      ))}
    </g>
  );
}

function YAxis({ ticks, y, show }: { ticks: number[]; y: (value: number) => number; show: boolean }) {
  return (
    <div className="ph-fin-yaxis" aria-hidden="true">
      {show && ticks.map((tick) => (
        <span key={tick} style={{ top: y(tick) }}>
          {formatAxisMoney(tick)}
        </span>
      ))}
    </div>
  );
}

// ── Net worth ───────────────────────────────────────────────────────────────

const NET_WORTH_GROUPS = [
  { key: "cash", label: "Cash", owed: false },
  { key: "investment", label: "Investments", owed: false },
  { key: "other", label: "Other", owed: false },
  { key: "debt", label: "Debt", owed: true },
] as const;

export function FinanceNetWorthPage({
  points,
  fromHost,
  now,
  accounts,
  currency,
  showBalances,
  todayIso,
}: {
  /** One point per day, oldest first, never empty. */
  points: FinanceNetWorthDay[];
  /** False when the Mac sent no daily history, so `points` is today's total alone. */
  fromHost: boolean;
  now: NetWorthNow;
  accounts: FinanceAccount[];
  currency: string;
  showBalances: boolean;
  todayIso: string;
}) {
  const latest = points.length - 1;
  const [range, setRange] = useState<NetWorthRangeKey>("1M");
  const activeRange = netWorthRangeEnabled(points.length, range) ? range : "1W";
  const first = netWorthRangeStart(points.length, activeRange);
  const [picked, setPicked] = useState<string | null>(null);
  const pickedIndex = picked ? points.findIndex((point) => point.date === picked) : -1;
  const selected = pickedIndex >= first ? pickedIndex : latest;
  const { ref, width, height } = usePlotSize(168);

  const visible = points.slice(first);
  const scale = niceScale(Math.min(...visible.map((p) => p.netWorth)), Math.max(...visible.map((p) => p.netWorth)));
  const x = (index: number) =>
    latest === first ? width / 2 : PAD.left + ((index - first) * (width - PAD.left - PAD.right)) / (latest - first);
  const y = (value: number) => PAD.top + ((scale.hi - value) * (height - PAD.top - PAD.bottom)) / (scale.hi - scale.lo);

  // A stretch of line is solid only where both of its days were saved from real balances, so the solid
  // line begins exactly on the first recorded day and the dashed line runs up to it.
  let recordedPath = "";
  let estimatedPath = "";
  for (let index = first; index < latest; index++) {
    const segment = `M${x(index).toFixed(2)} ${y(points[index].netWorth).toFixed(2)}L${x(index + 1).toFixed(2)} ${y(points[index + 1].netWorth).toFixed(2)}`;
    if (points[index].estimated || points[index + 1].estimated) estimatedPath += segment;
    else recordedPath += segment;
  }
  const hasEstimate = visible.some((point) => point.estimated);
  const firstRecorded = points.find((point) => !point.estimated);

  const point = points[selected];
  const kind = point.estimated ? "Estimated" : "Recorded";
  const dayLabel = formatShortIsoDate(point.date);
  const amountLabel = formatFinanceMoney(point.netWorth, currency, showBalances);
  const scrub = useScrub({ value: selected, min: first, max: latest, width, onSelect: (next) => setPicked(points[next].date) });

  const previous = latest > 0 ? points[latest - 1] : null;
  const lastDate = points[latest].date;
  const since = previous ? (lastDate === todayIso ? "yesterday" : formatShortIsoDate(previous.date)) : "";
  const change = previous ? now.netWorth - previous.netWorth : 0;

  const groups = NET_WORTH_GROUPS.map((group) => {
    const members = accounts.filter((account) =>
      group.owed ? isOwedAccount(account) : !isOwedAccount(account) && financeAccountGroup(account) === group.key,
    );
    const total = group.owed ? now.owed : group.key === "cash" ? now.cash : group.key === "investment" ? now.investments : now.other;
    return { ...group, members, total };
  }).filter((group) => group.members.length > 0);
  const money = (amount: number, owed: boolean) =>
    owed ? formatOwed(amount, currency, showBalances) : formatFinanceMoney(amount, currency, showBalances);

  return (
    <div className="ph-fin-body ph-fin-page" data-fin-page="net-worth">
      <section className="ph-fin-hero" aria-label="Net worth today">
        <p className="ph-fin-hero-label">As of {formatShortIsoDate(lastDate)} · {currency}</p>
        <p className="ph-fin-hero-value ph-fin-amt">{formatFinanceMoney(now.netWorth, currency, showBalances)}</p>
        {previous && showBalances && (
          <p className="ph-fin-hero-note">
            <b className={change < 0 ? undefined : "ph-fin-up"}>{formatChange(change, previous.netWorth, currency)}</b> since {since}
          </p>
        )}
      </section>

      <section className="ph-card ph-fin-chart-card" aria-label="Net worth over time">
        <div className="ph-fin-ranges" role="group" aria-label="Time range">
          {NET_WORTH_RANGES.map((item) => (
            <button
              key={item.key}
              type="button"
              aria-pressed={activeRange === item.key}
              aria-label={netWorthRangeEnabled(points.length, item.key) ? item.label : `${item.label}, not enough history yet`}
              disabled={!netWorthRangeEnabled(points.length, item.key)}
              onClick={() => setRange(item.key)}
            >
              {item.key}
            </button>
          ))}
        </div>

        <div className="ph-fin-chart">
          <YAxis ticks={scale.ticks} y={y} show={showBalances} />
          <div
            ref={ref}
            className="ph-fin-plot"
            role="slider"
            tabIndex={0}
            aria-label="Net worth by day"
            aria-valuemin={0}
            aria-valuemax={latest - first}
            aria-valuenow={selected - first}
            aria-valuetext={`${dayLabel}, ${showBalances ? amountLabel : "amount hidden"}, ${kind.toLowerCase()}`}
            {...scrub}
          >
            <svg viewBox={`0 0 ${width} ${height}`} aria-hidden="true">
              <GridLines ticks={scale.ticks} y={y} width={width} />
              <line className="ph-fin-crosshair" x1={x(selected)} x2={x(selected)} y1={PAD.top} y2={height - PAD.bottom} />
              <path className="ph-fin-series ph-fin-line-estimated" d={estimatedPath} />
              <path className="ph-fin-series ph-fin-line-recorded" d={recordedPath} />
              <circle
                className="ph-fin-point"
                data-estimated={point.estimated ? "" : undefined}
                r={5}
                cx={x(selected)}
                cy={y(point.netWorth)}
              />
            </svg>
          </div>
        </div>
        <div className="ph-fin-xaxis-ends" aria-hidden="true">
          <span>{latest === first ? "" : formatShortIsoDate(points[first].date)}</span>
          <span>{formatShortIsoDate(lastDate)}</span>
        </div>

        <div className="ph-fin-readout" aria-live="polite">
          <span className="ph-fin-readout-key">
            <i data-estimated={point.estimated ? "" : undefined} aria-hidden="true" />
            <span>{dayLabel} · {kind}</span>
          </span>
          <strong className="ph-fin-amt">{amountLabel}</strong>
        </div>

        {fromHost && firstRecorded && (
          <ul className="ph-fin-legend ph-fin-legend-stack" aria-label="Line styles">
            <li>
              <svg width="26" height="6" viewBox="0 0 26 6" aria-hidden="true">
                <path className="ph-fin-series ph-fin-line-recorded" d="M1 3H25" />
              </svg>
              Recorded daily since {formatShortIsoDate(firstRecorded.date)}
            </li>
            {hasEstimate && (
              <li>
                <svg width="26" height="6" viewBox="0 0 26 6" aria-hidden="true">
                  <path className="ph-fin-series ph-fin-line-estimated" d="M1 3H25" />
                </svg>
                Estimated from your transactions
              </li>
            )}
          </ul>
        )}
        <p className="ph-fin-footnote">
          {!fromHost
            ? "Only today’s total is available. Daily history appears once Deck on your Mac is updated and has synced."
            : hasEstimate || points.some((p) => p.estimated)
              ? `Balances are saved once a day${firstRecorded ? `, starting ${formatShortIsoDate(firstRecorded.date)}` : ""}. Other days are worked out from your transactions; investments and loans stay at today’s value.`
              : `Balances are saved once a day${firstRecorded ? `, starting ${formatShortIsoDate(firstRecorded.date)}` : ""}.`}
          {fromHost && !netWorthRangeEnabled(points.length, "MAX") && " Longer ranges unlock as more days of history build up."}
        </p>
      </section>

      <div className="ph-section" role="heading" aria-level={2}>Breakdown · {formatShortIsoDate(lastDate)}</div>
      <div className="ph-card ph-fin-breakdown">
        {groups.map((group, idx) => (
          <details key={group.key} className="ph-fin-group" open={idx === 0}>
            <summary>
              <ChevronRight size={16} />
              <span>{group.label}</span>
              <strong className="ph-fin-amt">{money(group.total, group.owed)}</strong>
            </summary>
            {group.members.map((account) => (
              <p key={account.accountId}>
                <span>{accountTitleWithMask(account)}</span>
                <span className="ph-fin-amt">{money(account.currentBalance ?? 0, group.owed)}</span>
              </p>
            ))}
          </details>
        ))}
      </div>
    </div>
  );
}

// ── Spending ────────────────────────────────────────────────────────────────

export function FinanceSpendingPage({
  monthKeys,
  current,
  previous,
  total,
  categories,
  currency,
  showBalances,
  onMonth,
  onPickMonth,
  onCategory,
}: {
  /** Newest first. */
  monthKeys: string[];
  current: MonthSpendSeries;
  /** The month before, or null when the linked banks have nothing that far back. */
  previous: MonthSpendSeries | null;
  total: number;
  categories: FinanceCategorySpend[];
  currency: string;
  showBalances: boolean;
  onMonth: (month: string) => void;
  onPickMonth: () => void;
  onCategory: (category: string) => void;
}) {
  const monthIdx = Math.max(0, monthKeys.indexOf(current.month));
  const inProgress = current.through < current.daysInMonth;
  const days = Math.max(current.daysInMonth, previous?.daysInMonth ?? 0);
  const [picked, setPicked] = useState<{ month: string; day: number } | null>(null);
  const day = picked && picked.month === current.month ? Math.min(days, picked.day) : Math.max(1, current.through);
  const [showAll, setShowAll] = useState(false);
  useEffect(() => setShowAll(false), [current.month]);
  const { ref, width, height } = usePlotSize(150);

  const comparison = previous ? compareSpend(current, previous) : null;
  const highest = Math.max(current.total, previous?.total ?? 0);
  const ceiling = highest > 0 ? highest * 1.06 : 1;
  const ticks = highest > 0 ? niceScale(0, highest, 4).ticks.filter((tick) => tick <= ceiling) : [0];
  const x = (dayOfMonth: number) => PAD.left + ((dayOfMonth - 1) * (width - PAD.left - PAD.right)) / Math.max(1, days - 1);
  const y = (amount: number) => PAD.top + ((ceiling - amount) * (height - PAD.top - PAD.bottom)) / ceiling;
  const linePoints = (series: MonthSpendSeries) =>
    series.cumulative.map((amount, index) => `${x(index + 1).toFixed(2)},${y(amount).toFixed(2)}`).join(" ");

  const read = (series: MonthSpendSeries) => {
    const waiting = day > series.through && series.through < series.daysInMonth; // a day that has not happened yet
    const shownDay = Math.max(1, Math.min(day, series.through)); // a shorter month reads its last day
    const amount = series.cumulative[shownDay - 1] ?? 0;
    const label = `${shortMonth(series.month)} ${waiting ? day : shownDay}`;
    const value = waiting ? "No data yet" : formatFinanceMoney(amount, currency, showBalances);
    return { waiting, shownDay, amount, label, value, spoken: `${label}: ${waiting ? "no data yet" : showBalances ? value : "amount hidden"}` };
  };
  const currentRead = read(current);
  const previousRead = previous ? read(previous) : null;
  const scrub = useScrub({ value: day, min: 1, max: days, width, onSelect: (next) => setPicked({ month: current.month, day: next }) });

  const xTicks: number[] = [];
  for (let tick = 1; tick <= days; tick += 7) xTicks.push(tick);

  const rest = categories.slice(4);
  const restTotal = rest.reduce((sum, cat) => sum + cat.amount, 0);
  const shownCategories = showAll ? categories : categories.slice(0, 4);
  const barParts = showAll || rest.length === 0
    ? categories.map((cat, idx) => ({ key: cat.category, amount: cat.amount, color: financeCategoryColor(idx) }))
    : [
        ...categories.slice(0, 4).map((cat, idx) => ({ key: cat.category, amount: cat.amount, color: financeCategoryColor(idx) })),
        { key: "\u0000rest", amount: restTotal, color: "var(--muted)" },
      ];

  return (
    <div className="ph-fin-body ph-fin-page" data-fin-page="spending">
      <div className="ph-fin-month" role="group" aria-label="Month">
        <button
          type="button"
          className="ph-icon"
          aria-label="Previous month"
          disabled={monthIdx >= monthKeys.length - 1}
          onClick={() => onMonth(monthKeys[monthIdx + 1])}
        >
          <ChevronLeft size={22} />
        </button>
        <button type="button" className="ph-fin-month-name" onClick={onPickMonth}>
          {formatFinanceMonth(current.month)}
          <ChevronDown size={16} />
        </button>
        <button
          type="button"
          className="ph-icon"
          aria-label="Next month"
          disabled={monthIdx === 0}
          onClick={() => onMonth(monthKeys[monthIdx - 1])}
        >
          <ChevronRight size={22} />
        </button>
      </div>

      <section className="ph-fin-hero" aria-live="polite">
        <p className="ph-fin-spent">
          <b className="ph-fin-amt">{formatFinanceMoney(total, currency, showBalances)}</b> {inProgress ? "spent so far" : "spent"}
        </p>
        {comparison && previous && showBalances && (
          <p className="ph-fin-hero-note">
            <b>
              {formatFinanceMoney(Math.abs(comparison.change), currency, true)} {comparison.change >= 0 ? "more" : "less"}
            </b>{" "}
            than{" "}
            {comparison.sameDay
              ? comparison.compareDay > 1
                ? `${shortMonth(previous.month)} 1–${comparison.compareDay}`
                : `${shortMonth(previous.month)} 1`
              : monthName(previous.month)}
            {comparison.percent !== null && ` (${comparison.change >= 0 ? "+" : "−"}${comparison.percent.toFixed(1)}%)`}
          </p>
        )}
      </section>

      <section className="ph-card ph-fin-chart-card" aria-label="Spending by day">
        <ul className="ph-fin-legend" aria-label="Lines">
          <li>
            <svg width="22" height="6" viewBox="0 0 22 6" aria-hidden="true">
              <path className="ph-fin-series ph-fin-line-current" d="M1 3H21" />
            </svg>
            {monthName(current.month)}
          </li>
          {previous && (
            <li>
              <svg width="22" height="6" viewBox="0 0 22 6" aria-hidden="true">
                <path className="ph-fin-series ph-fin-line-previous" d="M1 3H21" />
              </svg>
              {monthName(previous.month)}
            </li>
          )}
        </ul>
        <div className="ph-fin-chart ph-fin-chart-spend">
          <YAxis ticks={ticks} y={y} show={showBalances} />
          <div
            ref={ref}
            className="ph-fin-plot"
            role="slider"
            tabIndex={0}
            aria-label="Day of the month"
            aria-valuemin={1}
            aria-valuemax={days}
            aria-valuenow={day}
            aria-valuetext={`Day ${day}. ${[currentRead.spoken, previousRead?.spoken].filter(Boolean).join(". ")}.`}
            {...scrub}
          >
            <svg viewBox={`0 0 ${width} ${height}`} aria-hidden="true">
              <GridLines ticks={ticks} y={y} width={width} />
              {inProgress && (
                <line className="ph-fin-today-line" x1={x(current.through)} x2={x(current.through)} y1={PAD.top} y2={height - PAD.bottom} />
              )}
              {previous && <polyline className="ph-fin-series ph-fin-line-previous" points={linePoints(previous)} />}
              <polyline className="ph-fin-series ph-fin-line-current" points={linePoints(current)} />
              {inProgress && <circle className="ph-fin-dot ph-fin-dot-current" r={3} cx={x(current.through)} cy={y(current.total)} />}
              <line className="ph-fin-crosshair" x1={x(day)} x2={x(day)} y1={PAD.top} y2={height - PAD.bottom} />
              {previous && previousRead && !previousRead.waiting && (
                <circle className="ph-fin-dot ph-fin-dot-previous" r={4.5} cx={x(previousRead.shownDay)} cy={y(previousRead.amount)} />
              )}
              {!currentRead.waiting && (
                <circle className="ph-fin-dot ph-fin-dot-current" r={4.5} cx={x(currentRead.shownDay)} cy={y(currentRead.amount)} />
              )}
            </svg>
            {inProgress && (
              <span className="ph-fin-today-tag" aria-hidden="true" style={{ left: x(current.through) }}>
                Today
              </span>
            )}
          </div>
        </div>
        <div className="ph-fin-xaxis" aria-hidden="true">
          {xTicks.map((tick) => (
            <span key={tick} style={{ left: x(tick) }}>
              {tick}
            </span>
          ))}
        </div>

        <div className="ph-fin-readout-pair">
          <div data-series="current">
            <span className="ph-fin-readout-key">
              <i className="ph-fin-key-current" aria-hidden="true" />
              <span>{currentRead.label}</span>
            </span>
            <b className="ph-fin-amt">{currentRead.value}</b>
          </div>
          {previousRead && (
            <div data-series="previous">
              <span className="ph-fin-readout-key">
                <i className="ph-fin-key-previous" aria-hidden="true" />
                <span>{previousRead.label}</span>
              </span>
              <b className="ph-fin-amt">{previousRead.value}</b>
            </div>
          )}
        </div>
      </section>

      <div className="ph-section" role="heading" aria-level={2}>Categories</div>
      <div className="ph-card ph-fin-spend">
        {categories.length > 0 ? (
          <>
            <span className="ph-fin-split" aria-hidden="true">
              {barParts.map((part) => (
                <i key={part.key} style={{ flexGrow: Math.max(0.01, part.amount), background: part.color }} />
              ))}
            </span>
            <div className="ph-fin-cats">
              {shownCategories.map((cat, idx) => (
                <button key={cat.category} type="button" className="ph-fin-cat" onClick={() => onCategory(cat.category)}>
                  <i style={{ background: financeCategoryColor(idx) }} />
                  <span className="ph-grow">{cat.category}</span>
                  <b className="ph-fin-amt">{formatFinanceMoney(cat.amount, currency, showBalances)}</b>
                  <ChevronRight size={16} />
                </button>
              ))}
            </div>
            {rest.length > 0 && (
              <button type="button" className="ph-fin-more" aria-expanded={showAll} onClick={() => setShowAll((v) => !v)}>
                {showAll ? "Show fewer" : `Show all ${categories.length}`}
              </button>
            )}
          </>
        ) : (
          <p className="ph-sheet-text ph-fin-empty-spend">No spending recorded for this month.</p>
        )}
      </div>
    </div>
  );
}
