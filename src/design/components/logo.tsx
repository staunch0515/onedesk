import { cx } from "./cx";
import "./logo.css";

export interface LogoProps {
  /** What a screen reader says; the product's name. */
  label?: string;
  className?: string;
}

/** The OneDesk logo with its name (D1000). Light and dark themes each get their own version from tokens.css. */
export function Logo({ label = "OneDesk", className }: LogoProps) {
  return <span className={cx("od-logo", className)} role="img" aria-label={label} />;
}
