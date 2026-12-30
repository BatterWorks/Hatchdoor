import { useEffect, useRef, useState, type RefObject } from "react";

import { isWholeCode, NOT_A_CODE } from "./digits";
import { proofStands, type OwnPage } from "./ownPage";
import type { Refusal } from "./signInApi";

/** The proof that goes with a sensitive change (design system, "Field for the
 * proof"): asked in the same form, and not again for 15 minutes. */
export type Proof = {
  /** Whether the form shows the field. */
  needed: boolean;
  digits: string;
  setDigits: (digits: string) => void;
  error: string | null;
  field: RefObject<HTMLInputElement | null>;
  /** Whether the form can be sent. Says what is missing when not. */
  ready: () => boolean;
  /** To send along, or nothing while an earlier proof counts. */
  given: () => string | undefined;
  /** Whether `refusal` was about the proof, and is now shown at its field. */
  refused: (refusal: Refusal) => boolean;
};

/** `page`: `null` to ask whatever proof there is. */
export function useProof(page: OwnPage | null): Proof {
  const [digits, setDigits] = useState("");
  const [error, setError] = useState<string | null>(null);
  // Whether one that was read as standing no longer does.
  const [ranOut, setRanOut] = useState(() => !page || !proofStands(page));
  const [askedAgain, setAskedAgain] = useState(false);
  const field = useRef<HTMLInputElement>(null);
  const needed = ranOut || !page?.proved_until;
  // It was not in the form until the server asked for it.
  useEffect(() => {
    if (askedAgain) {
      field.current?.focus();
    }
  }, [askedAgain]);
  return {
    needed,
    digits,
    setDigits: (typed) => {
      setDigits(typed);
      setError(null);
    },
    error,
    field,
    ready: () => {
      if (needed && !isWholeCode(digits)) {
        setError(NOT_A_CODE);
        field.current?.focus();
        return false;
      }
      return true;
    },
    given: () => (needed ? digits : undefined),
    refused: ({ code, message }) => {
      if (code === "proof_needed" || code === "wrong_proof") {
        setRanOut(true);
        setAskedAgain(true);
        setError(message);
        setDigits("");
        field.current?.focus();
        return true;
      }
      if (code !== null) {
        // Refused for another reason, so the proof was taken.
        setRanOut(false);
        setAskedAgain(false);
        setDigits("");
      }
      return false;
    },
  };
}
