import {
  useEffect,
  useId,
  useRef,
  useState,
  type ReactNode,
  type Ref,
} from "react";

import { Brand, ThemeCycler } from "../../components/Brand";
import { SwitchedOffInput } from "../../components/HiddenInDemo";
import { UiButton } from "../../components/ui";
import { useIsVisitor } from "../../lib/visiting";
import { useHelp, type HelpLocation } from "../help";
import { isWholeCode, onlyDigits } from "./digits";
import { ErrorLine } from "./ErrorLine";
import { LOOKS, type Look } from "./looks";
import { useSignInDays } from "./signInApi";
import { sendLabel, type Slowed } from "./useSlowed";

type FootLink = { label: string; onClick: () => void };

/** The page every part of signing in is drawn on: the brand, one box, and a
 * line of text links under it. */
export function AccessPage({
  title,
  step,
  takesFocus = false,
  children,
  footLink,
  otherLink,
}: {
  title: string;
  /** "Step 1 of 3", on a setup page. */
  step?: string;
  /** The title takes the focus when no field did, on a page that comes after
   * another one. */
  takesFocus?: boolean;
  children: ReactNode;
  /** The text link at the left, under the box. */
  footLink?: FootLink;
  /** The one at the right, in place of Help. */
  otherLink?: FootLink;
}) {
  const { openHelp } = useHelp();
  const titleId = useId();
  const heading = useRef<HTMLHeadingElement>(null);
  useEffect(() => {
    if (takesFocus && document.activeElement === document.body) {
      heading.current?.focus();
    }
  }, [takesFocus]);
  const right = otherLink ?? { label: "Help", onClick: () => openHelp() };
  useEffect(() => {
    // Whatever note was open, its title goes from the tab with it.
    const before = document.title;
    document.title = "Hatchdoor";
    return () => {
      document.title = before;
    };
  }, []);
  return (
    <main className="access-page" aria-labelledby={titleId}>
      <ThemeCycler />
      <div className="access-column">
        <Brand />
        <div className="modal-panel access-box">
          {step ? <p className="access-step">{step}</p> : null}
          <h2 id={titleId} ref={heading} tabIndex={takesFocus ? -1 : undefined}>
            {title}
          </h2>
          {children}
        </div>
        <div className="access-foot">
          {footLink ? (
            <button
              type="button"
              className="help-link"
              onClick={footLink.onClick}
            >
              {footLink.label}
            </button>
          ) : (
            <span />
          )}
          <button type="button" className="help-link" onClick={right.onClick}>
            {right.label}
          </button>
        </div>
      </div>
    </main>
  );
}

/** A text link that opens the manual at `to`. */
export function ManualLink({
  to,
  children,
}: {
  to: HelpLocation;
  children: ReactNode;
}) {
  const { openHelp } = useHelp();
  return (
    <button
      type="button"
      className="help-link"
      onClick={() => openHelp(to.page, to.heading)}
    >
      {children}
    </button>
  );
}

/** Why the form was refused, or that it has to wait. */
export function AccessError({
  message,
  slowed,
}: {
  message: string | null;
  slowed?: Slowed;
}) {
  if (slowed?.message) {
    return (
      <p className="access-warn" role="status">
        {slowed.message}
      </p>
    );
  }
  return message ? (
    <p className="access-error" role="alert">
      {message}
    </p>
  ) : null;
}

export function NameField({
  value,
  onChange,
  inputRef,
  hint,
}: {
  value: string;
  onChange: (value: string) => void;
  inputRef?: Ref<HTMLInputElement>;
  hint?: string;
}) {
  const id = useId();
  return (
    <div className="field">
      <label className="field-label" htmlFor={id}>
        Sign-in name
      </label>
      <input
        ref={inputRef}
        id={id}
        className="field-input"
        type="text"
        name="username"
        autoComplete="username"
        autoCapitalize="none"
        autoCorrect="off"
        spellCheck={false}
        autoFocus
        aria-describedby={hint ? `${id}-hint` : undefined}
        value={value}
        onChange={(event) => onChange(event.target.value)}
      />
      {hint ? (
        <p id={`${id}-hint`} className="access-hint">
          {hint}
        </p>
      ) : null}
    </div>
  );
}

export function PasswordField({
  label = "Password",
  name = "password",
  value,
  onChange,
  inputRef,
  fresh = false,
  autoComplete = fresh ? "new-password" : "current-password",
  autoFocus = false,
  hint,
  error = null,
  look = "access",
}: {
  label?: string;
  /** What a password manager goes by. */
  name?: string;
  value: string;
  onChange: (value: string) => void;
  inputRef?: Ref<HTMLInputElement>;
  /** A password being chosen, which a password manager may offer to make. */
  fresh?: boolean;
  /** "off" for a secret that is nobody's password. */
  autoComplete?: string;
  autoFocus?: boolean;
  hint?: string;
  /** What is wrong with it, for a form that says so at the field. */
  error?: string | null;
  look?: Look;
}) {
  const id = useId();
  const classes = LOOKS[look];
  const [shown, setShown] = useState(false);
  if (useIsVisitor()) {
    return (
      <div className={classes.field}>
        <label className={classes.label} htmlFor={id}>
          {label}
        </label>
        <SwitchedOffInput id={id} />
      </div>
    );
  }
  return (
    <div className={classes.field}>
      <label className={classes.label} htmlFor={id}>
        {label}
      </label>
      <div className="access-password">
        <input
          ref={inputRef}
          id={id}
          className={classes.input}
          type={shown ? "text" : "password"}
          name={name}
          autoComplete={autoComplete}
          autoCapitalize="none"
          autoCorrect="off"
          spellCheck={false}
          autoFocus={autoFocus}
          aria-invalid={error !== null || undefined}
          aria-describedby={describedBy(id, error, hint)}
          value={value}
          onChange={(event) => onChange(event.target.value)}
        />
        <button
          type="button"
          className={classes.link}
          aria-label={`${shown ? "Hide" : "Show"} ${/^(your|the) /i.test(label) ? "" : "the "}${label.toLowerCase()}`}
          onClick={() => setShown((current) => !current)}
        >
          {shown ? "Hide" : "Show"}
        </button>
      </div>
      <ErrorLine id={`${id}-error`} message={error} />
      {hint ? (
        <p id={`${id}-hint`} className={classes.hint}>
          {hint}
        </p>
      ) : null}
    </div>
  );
}

const describedBy = (id: string, error: string | null, hint?: string) =>
  [error ? `${id}-error` : "", hint ? `${id}-hint` : ""]
    .filter(Boolean)
    .join(" ") || undefined;

/** The six digits an authenticator app shows. */
export function DigitsField({
  label = "Six digits",
  labelHidden = false,
  value,
  onChange,
  onWhole,
  inputRef,
  autoFocus = false,
  hint,
  error = null,
  look = "access",
}: {
  label?: string;
  /** Where the text above the field already says it. */
  labelHidden?: boolean;
  value: string;
  onChange: (value: string) => void;
  /** The sixth digit was typed, where that sends the code. */
  onWhole?: (code: string) => void;
  inputRef?: Ref<HTMLInputElement>;
  autoFocus?: boolean;
  hint?: string;
  error?: string | null;
  look?: Look;
}) {
  const id = useId();
  const classes = LOOKS[look];
  return (
    <div className={classes.field}>
      {labelHidden ? null : (
        <label className={classes.label} htmlFor={id}>
          {label}
        </label>
      )}
      <input
        ref={inputRef}
        id={id}
        className={`${classes.input} access-digits`}
        aria-label={labelHidden ? label : undefined}
        aria-invalid={error !== null || undefined}
        aria-describedby={describedBy(id, error, hint)}
        type="text"
        name="one-time-code"
        inputMode="numeric"
        autoComplete="one-time-code"
        placeholder="000000"
        autoFocus={autoFocus}
        value={value}
        onChange={(event) => {
          const typed = onlyDigits(event.target.value);
          onChange(typed);
          if (isWholeCode(typed) && typed !== value) {
            onWhole?.(typed);
          }
        }}
      />
      <ErrorLine id={`${id}-error`} message={error} />
      {hint ? (
        <p id={`${id}-hint`} className={classes.hint}>
          {hint}
        </p>
      ) : null}
    </div>
  );
}

export function KeepSignedIn({
  checked,
  onChange,
}: {
  checked: boolean;
  onChange: (checked: boolean) => void;
}) {
  const days = useSignInDays();
  return (
    <label className="access-tick">
      <input
        type="checkbox"
        checked={checked}
        onChange={(event) => onChange(event.target.checked)}
      />
      <span>
        Keep me signed in on this device
        <small>
          For {days} day{days === 1 ? "" : "s"}. Leave it off on a computer you
          share.
        </small>
      </span>
    </label>
  );
}

export function SubmitButton({
  busy = false,
  wait = 0,
  children,
}: {
  busy?: boolean;
  /** Seconds until it can be pressed. */
  wait?: number;
  children: ReactNode;
}) {
  return (
    <UiButton
      type="submit"
      className="is-primary access-submit"
      disabled={busy || wait > 0}
    >
      {sendLabel(wait, children)}
    </UiButton>
  );
}
