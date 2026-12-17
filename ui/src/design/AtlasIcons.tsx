/**
 * Crisp 16x16 minimalist outline SVG icons mirroring macOS AtlasTerm SF Symbols
 * (sidebar.left, sidebar.right, plus, rectangle.split.2x1, 1x2, 3x1, square.grid.2x2,
 * arrow.up.left.and.arrow.down.right, arrow.up.right.square, chevron.right, xmark, sun, moon).
 */

interface IconProps {
  size?: number;
  className?: string;
}

const baseProps = (size: number, className?: string) => ({
  width: size,
  height: size,
  viewBox: "0 0 16 16",
  fill: "none",
  stroke: "currentColor",
  strokeWidth: 1.35,
  strokeLinecap: "round" as const,
  strokeLinejoin: "round" as const,
  className,
  "aria-hidden": true,
});

export function IconSidebarLeft({ size = 15, className }: IconProps) {
  return (
    <svg {...baseProps(size, className)}>
      <rect x="1.75" y="2.5" width="12.5" height="11" rx="2" />
      <line x1="6" y1="2.5" x2="6" y2="13.5" />
      <line x1="3.4" y1="5.4" x2="4.6" y2="5.4" />
      <line x1="3.4" y1="7.8" x2="4.6" y2="7.8" />
    </svg>
  );
}

export function IconSidebarRight({ size = 15, className }: IconProps) {
  return (
    <svg {...baseProps(size, className)}>
      <rect x="1.75" y="2.5" width="12.5" height="11" rx="2" />
      <line x1="10" y1="2.5" x2="10" y2="13.5" />
      <line x1="11.4" y1="5.4" x2="12.6" y2="5.4" />
      <line x1="11.4" y1="7.8" x2="12.6" y2="7.8" />
    </svg>
  );
}

export function IconPlus({ size = 14, className }: IconProps) {
  return (
    <svg {...baseProps(size, className)}>
      <line x1="8" y1="3" x2="8" y2="13" />
      <line x1="3" y1="8" x2="13" y2="8" />
    </svg>
  );
}

export function IconClose({ size = 11, className }: IconProps) {
  return (
    <svg {...baseProps(size, className)} strokeWidth={1.6}>
      <line x1="4" y1="4" x2="12" y2="12" />
      <line x1="12" y1="4" x2="4" y2="12" />
    </svg>
  );
}

export function IconChevronRight({ size = 10, className }: IconProps) {
  return (
    <svg {...baseProps(size, className)} strokeWidth={1.8}>
      <polyline points="6,3.5 10.5,8 6,12.5" />
    </svg>
  );
}

export function IconLayout2Cols({ size = 15, className }: IconProps) {
  return (
    <svg {...baseProps(size, className)}>
      <rect x="1.75" y="2.5" width="12.5" height="11" rx="2" />
      <line x1="8" y1="2.5" x2="8" y2="13.5" />
    </svg>
  );
}

export function IconLayout2Stacked({ size = 15, className }: IconProps) {
  return (
    <svg {...baseProps(size, className)}>
      <rect x="1.75" y="2.5" width="12.5" height="11" rx="2" />
      <line x1="1.75" y1="8" x2="14.25" y2="8" />
    </svg>
  );
}

export function IconLayout3Cols({ size = 15, className }: IconProps) {
  return (
    <svg {...baseProps(size, className)}>
      <rect x="1.75" y="2.5" width="12.5" height="11" rx="2" />
      <line x1="6" y1="2.5" x2="6" y2="13.5" />
      <line x1="10" y1="2.5" x2="10" y2="13.5" />
    </svg>
  );
}

export function IconLayout4Grid({ size = 15, className }: IconProps) {
  return (
    <svg {...baseProps(size, className)}>
      <rect x="1.75" y="2.5" width="12.5" height="11" rx="2" />
      <line x1="8" y1="2.5" x2="8" y2="13.5" />
      <line x1="1.75" y1="8" x2="14.25" y2="8" />
    </svg>
  );
}

export function IconExpand({ size = 14, className }: IconProps) {
  return (
    <svg {...baseProps(size, className)}>
      <polyline points="6.5,2.5 2.5,2.5 2.5,6.5" />
      <line x1="2.5" y1="2.5" x2="6.8" y2="6.8" />
      <polyline points="9.5,13.5 13.5,13.5 13.5,9.5" />
      <line x1="13.5" y1="13.5" x2="9.2" y2="9.2" />
    </svg>
  );
}

export function IconMoveToTab({ size = 12, className }: IconProps) {
  return (
    <svg {...baseProps(size, className)}>
      <path d="M9.5 2.5h4v4" />
      <line x1="13.5" y1="2.5" x2="8" y2="8" />
      <path d="M12.5 9v3a1.5 1.5 0 0 1-1.5 1.5H4A1.5 1.5 0 0 1 2.5 12V5A1.5 1.5 0 0 1 4 3.5h3" />
    </svg>
  );
}

export function IconSun({ size = 14, className }: IconProps) {
  return (
    <svg {...baseProps(size, className)}>
      <circle cx="8" cy="8" r="2.75" />
      <line x1="8" y1="1.8" x2="8" y2="3.2" />
      <line x1="8" y1="12.8" x2="8" y2="14.2" />
      <line x1="1.8" y1="8" x2="3.2" y2="8" />
      <line x1="12.8" y1="8" x2="14.2" y2="8" />
      <line x1="3.6" y1="3.6" x2="4.6" y2="4.6" />
      <line x1="11.4" y1="11.4" x2="12.4" y2="12.4" />
      <line x1="12.4" y1="3.6" x2="11.4" y2="4.6" />
      <line x1="4.6" y1="11.4" x2="3.6" y2="12.4" />
    </svg>
  );
}

export function IconMoon({ size = 14, className }: IconProps) {
  return (
    <svg {...baseProps(size, className)}>
      <path d="M12.8 9.8A5.2 5.2 0 0 1 6.2 3.2a5.2 5.2 0 1 0 6.6 6.6Z" />
    </svg>
  );
}

export function IconGear({ size = 14, className }: IconProps) {
  return (
    <svg {...baseProps(size, className)}>
      <circle cx="8" cy="8" r="2.1" />
      <path d="M8 1.8v1.6M8 12.6v1.6M1.8 8h1.6M12.6 8h1.6M3.6 3.6l1.15 1.15M11.25 11.25l1.15 1.15M12.4 3.6l-1.15 1.15M4.75 11.25 3.6 12.4" />
      <circle cx="8" cy="8" r="4.6" />
    </svg>
  );
}

export function IconFolder({ size = 13, className }: IconProps) {
  return (
    <svg {...baseProps(size, className)}>
      <path d="M2 4.5A1.5 1.5 0 0 1 3.5 3h2.6l1.4 1.5h5A1.5 1.5 0 0 1 14 6v5.5A1.5 1.5 0 0 1 12.5 13h-9A1.5 1.5 0 0 1 2 11.5v-7Z" />
    </svg>
  );
}

export function IconTerminal({ size = 13, className }: IconProps) {
  return (
    <svg {...baseProps(size, className)}>
      <polyline points="3.5,5.5 6.5,8 3.5,10.5" />
      <line x1="8" y1="10.5" x2="12.5" y2="10.5" />
    </svg>
  );
}

export function IconBranch({ size = 12, className }: IconProps) {
  return (
    <svg {...baseProps(size, className)}>
      <circle cx="4.5" cy="3.5" r="1.5" />
      <circle cx="4.5" cy="12.5" r="1.5" />
      <circle cx="11.5" cy="6" r="1.5" />
      <line x1="4.5" y1="5" x2="4.5" y2="11" />
      <path d="M11.5 7.5c0 2.5-3.5 2-7 3.5" />
    </svg>
  );
}

export function IconSparkles({ size = 14, className }: IconProps) {
  return (
    <svg {...baseProps(size, className)}>
      <path d="M8 2.2 9.4 6.2 13.4 7.6 9.4 9 8 13 6.6 9 2.6 7.6 6.6 6.2 8 2.2Z" />
    </svg>
  );
}

export function IconHistory({ size = 14, className }: IconProps) {
  return (
    <svg {...baseProps(size, className)}>
      <path d="M3 8a5 5 0 1 0 1.4-3.5L3 6" />
      <polyline points="3,3.2 3,6 5.8,6" />
      <polyline points="8,5.2 8,8.2 10.2,9.5" />
    </svg>
  );
}

export function IconPlay({ size = 11, className }: IconProps) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 16 16"
      fill="currentColor"
      className={className}
      aria-hidden="true"
    >
      <path d="M4.5 3.2 13 8l-8.5 4.8V3.2Z" />
    </svg>
  );
}

export function IconStar({
  size = 12,
  filled = false,
  className,
}: IconProps & { filled?: boolean }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 16 16"
      fill={filled ? "currentColor" : "none"}
      stroke="currentColor"
      strokeWidth={1.35}
      strokeLinecap="round"
      strokeLinejoin="round"
      className={className}
      aria-hidden="true"
    >
      <path d="M8 2.2 9.8 5.8 13.8 6.4 10.9 9.2 11.6 13.2 8 11.3 4.4 13.2 5.1 9.2 2.2 6.4 6.2 5.8 8 2.2Z" />
    </svg>
  );
}

export function IconSearch({ size = 12, className }: IconProps) {
  return (
    <svg {...baseProps(size, className)}>
      <circle cx="7" cy="7" r="4.2" />
      <line x1="10.2" y1="10.2" x2="13.5" y2="13.5" />
    </svg>
  );
}
