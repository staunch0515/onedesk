import type { ReactNode } from "react";
import { Logo } from "./logo";
import "./sign-in-frame.css";

export interface SignInFrameProps {
  title: ReactNode;
  /** One or two sentences under the title. */
  lead?: ReactNode;
  /** Small print at the bottom (who runs this host, what clearing the site's data means). */
  foot?: ReactNode;
  children: ReactNode;
}

/** A page before the workbench (the web version's sign-in, stage 4.5 §8.3): one column in the middle. */
export function SignInFrame({ title, lead, foot, children }: SignInFrameProps) {
  return (
    <main className="od-sign-in">
      <div className="od-sign-in__column">
        <Logo />
        <h1 className="od-sign-in__title">{title}</h1>
        {lead && <p className="od-sign-in__lead">{lead}</p>}
        {children}
        {foot && <div className="od-sign-in__foot">{foot}</div>}
      </div>
    </main>
  );
}

/** A code to compare by eye (the check code both screens show). */
export function SignInCode({ children }: { children: ReactNode }) {
  return <div className="od-sign-in__code od-mono">{children}</div>;
}
