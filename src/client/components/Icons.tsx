import type { SVGProps } from "react";

type SvgProps = SVGProps<SVGSVGElement>;

/** Official Google Antigravity logo adapted to single-color ink (1:1 app icon proportions). */
export function AntigravityMark(props: SvgProps) {
  return (
    <svg viewBox="0 0 24 24" fill="currentColor" aria-hidden="true" {...props}>
      <path d="M12 2.75c1.85 0 2.9 1.65 4.2 5.45l2.75 7.95c.92 2.65 2.02 3.92 2.62 4.45.45.4.18.9-.42.9-.82 0-1.95-.78-3.02-2.25-1.52-2.08-3.42-5.6-6.13-5.6s-4.61 3.52-6.13 5.6C4.8 20.72 3.67 21.5 2.85 21.5c-.6 0-.87-.5-.42-.9.6-.53 1.7-1.8 2.62-4.45L7.8 8.2C9.1 4.4 10.15 2.75 12 2.75Z" />
    </svg>
  );
}

/** Crisp geometric T3 Code monogram mark for status indicators and triggers. */
export function T3CodeMark(props: SvgProps) {
  return (
    <svg
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.75}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      {...props}
    >
      <path d="M4.6 5.5h6.2" />
      <path d="M7.7 5.5v13" />
      <path d="M13.3 5.5h3.1a2.7 3.05 0 0 1 0 6.1h-1.8" />
      <path d="M14.6 11.6h2a2.95 3.45 0 0 1 0 6.9h-3.3" />
    </svg>
  );
}

const strokeBase: SvgProps = {
  viewBox: "0 0 24 24",
  fill: "none",
  stroke: "currentColor",
  strokeWidth: 1.8,
  strokeLinecap: "round",
  strokeLinejoin: "round",
  "aria-hidden": true,
};

export function IconPlus(props: SvgProps) {
  return (
    <svg {...strokeBase} {...props}>
      <path d="M12 5v14" />
      <path d="M5 12h14" />
    </svg>
  );
}

export function IconRefresh(props: SvgProps) {
  return (
    <svg {...strokeBase} {...props}>
      <path d="M21 12a9 9 0 0 0-9-9 9.75 9.75 0 0 0-6.74 2.74L3 8" />
      <path d="M3 3v5h5" />
      <path d="M3 12a9 9 0 0 0 9 9 9.75 9.75 0 0 0 6.74-2.74L21 16" />
      <path d="M21 21v-5h-5" />
    </svg>
  );
}

export function IconMore(props: SvgProps) {
  return (
    <svg viewBox="0 0 24 24" fill="currentColor" aria-hidden="true" {...props}>
      <circle cx="6" cy="12" r="1.5" />
      <circle cx="12" cy="12" r="1.5" />
      <circle cx="18" cy="12" r="1.5" />
    </svg>
  );
}

export function IconSettings(props: SvgProps) {
  return (
    <svg {...strokeBase} {...props}>
      <path d="M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z" />
      <circle cx="12" cy="12" r="3" />
    </svg>
  );
}

export function IconSearch(props: SvgProps) {
  return (
    <svg {...strokeBase} {...props}>
      <circle cx="11" cy="11" r="7.5" />
      <path d="m20.5 20.5-4.1-4.1" />
    </svg>
  );
}

export function IconClearX(props: SvgProps) {
  return (
    <svg {...strokeBase} {...props}>
      <path d="M18 6 6 18" />
      <path d="M6 6l12 12" />
    </svg>
  );
}

export function IconCards(props: SvgProps) {
  return (
    <svg {...strokeBase} {...props}>
      <rect x="3" y="3" width="7" height="7" rx="1" />
      <rect x="14" y="3" width="7" height="7" rx="1" />
      <rect x="3" y="14" width="7" height="7" rx="1" />
      <rect x="14" y="14" width="7" height="7" rx="1" />
    </svg>
  );
}

export function IconList(props: SvgProps) {
  return (
    <svg {...strokeBase} {...props}>
      <path d="M8 6h13" />
      <path d="M8 12h13" />
      <path d="M8 18h13" />
      <path d="M3 6h.01" />
      <path d="M3 12h.01" />
      <path d="M3 18h.01" />
    </svg>
  );
}
