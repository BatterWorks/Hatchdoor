import { useEffect, useRef, useState, type RefObject } from "react";

import { isWholeCode, NOT_A_CODE } from "./digits";
import { proofStands, type OwnPage } from "./ownPage";
import type { Refusal } from "./signInApi";
import { useSlowed, type Slowed } from "./useSlowed";

/** The proof that goes with a sensitive change (design system, "Field for the
 * proof"): asked in the same form, and not again for 15 minutes. */
export type Proof = {
  /** Whether the form shows the field. */
  needed: boolean;
  /** What it is: the code from their phone, or the password of someone who has
   * none. */
  by: "code" | "password";
  typed: string;
  setTyped: (typed: string) => void;
  error: string | null;
  field: RefObject<HTMLInputElement | null>;
  /** Too many wrong ones, or wrong passwords in the same form. */
  slowed: Slowed;
  /** Whether the form can be sent. Says what is missing when not. */
  ready: () => boolean;
  /** To send along, or nothing while an earlier proof counts. */
  given: () => string | undefined;
  /** Whether `refusal` was about the proof, and is now shown at its field. */
  refused: (refusal: Refusal) => boolean;
};

/** `page`: `null` while it is not read yet. `isAsked`: whether this
 * change asks for one at all, as far as the page knows. The server can still
 * ask. */
export function useProof(page: OwnPage | null, isAsked = true): Proof {
  const by = page?.authenticator === null ? "password" : "code";
  const [typed, setTyped] = useState("");
  const [error, setError] = useState<string | null>(null);
  // Whether one that was read as standing no longer does.
  const [ranOut, setRanOut] = useState(
    () => isAsked && (!page || !proofStands(page)),
  );
  const [askedAgain, setAskedAgain] = useState(false);
  const field = useRef<HTMLInputElement>(null);
  const slowed = useSlowed();
  const needed = ranOut || (isAsked && !page?.proved_until);
  // It was not in the form until the server asked for it.
  useEffect(() => {
    if (askedAgain) {
      field.current?.focus();
    }
  }, [askedAgain]);
  return {
    needed,
    by,
    typed,
    setTyped: (next) => {
      setTyped(next);
      setError(null);
    },
    error,
    field,
    slowed,
    ready: () => {
      if (slowed.wait > 0) {
        return false;
      }
      const isWhole = by === "password" ? typed !== "" : isWholeCode(typed);
      if (needed && !isWhole) {
        setError(by === "password" ? "Type your password." : NOT_A_CODE);
        field.current?.focus();
        return false;
      }
      return true;
    },
    given: () => (needed ? typed : undefined),
    refused: (refusal) => {
      const { code, message } = refusal;
      if (slowed.by(refusal)) {
        setTyped("");
        return true;
      }
      if (code === "proof_needed" || code === "wrong_proof") {
        setRanOut(true);
        setAskedAgain(true);
        setError(message);
        setTyped("");
        field.current?.focus();
        return true;
      }
      if (code !== null) {
        // Refused for another reason, so the proof was taken.
        setRanOut(false);
        setAskedAgain(false);
        setTyped("");
      }
      return false;
    },
  };
}
