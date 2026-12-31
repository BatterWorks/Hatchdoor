import { useRef, useState, type FormEvent, type RefObject } from "react";

import { isWholeCode, NOT_A_CODE } from "./digits";
import { missingChars, tooShort } from "./passwordRules";
import type { Credentials, NewAuthenticator, SignInAnswer } from "./signInApi";
import { useSlowed, type Slowed } from "./useSlowed";

/** What someone who comes in has chosen so far. The digits and the key come once
 * the server has asked for them. */
export type Chosen = Omit<Credentials, "name">;

/** How someone who comes in by a one-time link chooses their password and adds
 * their authenticator app, for the setup, an invite and a reset link.
 * `FirstWayIn` draws it. */
export type JoiningSteps = {
  step: "password" | "phone";
  password: string;
  setPassword: (password: string) => void;
  passwordField: RefObject<HTMLInputElement | null>;
  authenticator: NewAuthenticator | null;
  digits: string;
  setDigits: (digits: string) => void;
  digitsField: RefObject<HTMLInputElement | null>;
  keep: boolean;
  setKeep: (keep: boolean) => void;
  error: string | null;
  busy: boolean;
  slowed: Slowed;
  takePassword: (event: FormEvent) => void;
  takeDigits: (event: FormEvent) => void;
  /** To an empty slate, but for the password. */
  backToPassword: () => void;
  /** Where to go once the server calls the link dead. */
  onLinkDied: () => void;
};

export function useFirstWayIn({
  finish,
  deadLinkCode,
  endsWithPassword = false,
  onSignedIn,
  onDeadLink,
  onNameRefused,
}: {
  finish: (chosen: Chosen) => Promise<SignInAnswer>;
  /** What the server calls a link that stopped working. */
  deadLinkCode: string;
  /** Whether the password alone can finish it, with no digits after it. */
  endsWithPassword?: boolean;
  onSignedIn: () => void;
  onDeadLink: () => void;
  /** Where the page asked for a sign-in name too. */
  onNameRefused?: (message: string) => void;
}): JoiningSteps {
  const [step, setStep] = useState<"password" | "phone">("password");
  const [password, setPassword] = useState("");
  const [authenticator, setAuthenticator] = useState<NewAuthenticator | null>(
    null,
  );
  const [digits, setDigits] = useState("");
  const [keep, setKeep] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const slowed = useSlowed();
  // One whose answer got lost may well have been finished.
  const unanswered = useRef(false);
  const passwordField = useRef<HTMLInputElement>(null);
  const digitsField = useRef<HTMLInputElement>(null);

  const goTo = (next: typeof step, message: string | null = null) => {
    setError(message);
    setStep(next);
    setDigits("");
  };

  // After a lost answer the app knows better what comes next: the sign-in
  // page, once there is somebody to sign in as.
  const onLinkDied = () => (unanswered.current ? onSignedIn : onDeadLink)();

  /** Ask the server, with the digits once there are any. */
  const send = async (typed?: { digits: string; key: string }) => {
    setError(null);
    setBusy(true);
    const { refused } = await finish({ password, keep, ...typed });
    if (!refused) {
      onSignedIn();
      return;
    }
    setBusy(false);
    if (slowed.by(refused)) {
      setDigits("");
      return;
    }
    if (refused.code === null && (typed || endsWithPassword)) {
      unanswered.current = true;
    }
    if (refused.code === "authenticator_setup_needed") {
      // Going back and forth keeps the key their app may hold already, unless
      // it carries another name.
      const fresh = refused.authenticator ?? null;
      const nameIn = (address?: string) => address?.split("?")[0];
      setAuthenticator((had) =>
        had && nameIn(had.address) === nameIn(fresh?.address) ? had : fresh,
      );
      goTo("phone");
    } else if (refused.code === deadLinkCode) {
      onLinkDied();
    } else if (refused.field === "sign_in_name" && onNameRefused) {
      goTo("password");
      onNameRefused(refused.message);
    } else if (refused.field === "password") {
      goTo("password", refused.message);
      passwordField.current?.focus();
    } else {
      setError(refused.message);
      if (refused.code === "wrong_authenticator_code") {
        setDigits("");
        digitsField.current?.focus();
      }
    }
  };

  return {
    step,
    password,
    setPassword,
    passwordField,
    authenticator,
    digits,
    setDigits,
    digitsField,
    keep,
    setKeep,
    error,
    busy,
    slowed,
    takePassword: (event) => {
      event.preventDefault();
      if (busy || slowed.wait > 0) {
        return;
      }
      if (missingChars(password) > 0) {
        setError(tooShort());
        passwordField.current?.focus();
        return;
      }
      void send();
    },
    takeDigits: (event) => {
      event.preventDefault();
      if (busy || slowed.wait > 0 || !authenticator) {
        return;
      }
      if (!isWholeCode(digits)) {
        setError(NOT_A_CODE);
        digitsField.current?.focus();
        return;
      }
      void send({ digits, key: authenticator.key });
    },
    backToPassword: () => goTo("password"),
    onLinkDied,
  };
}
