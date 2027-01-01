import { useEffect, useRef, useState, type RefObject } from "react";

import { isDemoRefusal } from "../../lib/nothingChanges";
import { useIsVisitor } from "../../lib/visiting";
import { isWholeCode, NOT_A_CODE } from "./digits";
import { proofStands, workingTie, type OwnPage } from "./ownPage";
import type { Refusal } from "./signInApi";
import { useSlowed, type Slowed } from "./useSlowed";

/** The proof that goes with a sensitive change (design system, "Field for the
 * proof"): asked in the same form, and not again for 15 minutes. */
export type Proof = {
  /** Whether the form shows the field. */
  needed: boolean;
  /** What it is: the code from their phone, or the password of someone who has
   * none, or for someone with neither a fresh sign-in at the outside service. */
  by: "code" | "password" | "service";
  /** The service where a fresh sign-in is proof too. */
  service: string | null;
  /** Whether the question to go there is open. */
  isLeaving: boolean;
  setIsLeaving: (isLeaving: boolean) => void;
  typed: string;
  setTyped: (typed: string) => void;
  error: string | null;
  field: RefObject<HTMLInputElement | null>;
  /** Too many wrong ones, or wrong passwords in the same form. */
  slowed: Slowed;
  /** Whether a demo refused the form, so that it can only be closed. */
  isRefusedOnADemo: boolean;
  /** Whether the form can be sent. Says what is missing when not. */
  ready: () => boolean;
  /** To send along, or nothing while an earlier proof counts. */
  given: () => string | undefined;
  /** Whether `refusal` is dealt with here. One about the proof shows at its
   * field. One of a demo sets `isRefusedOnADemo`, which the form has to show. */
  refused: (refusal: Refusal) => boolean;
};

/** `page`: `null` while it is not read yet. `isAsked`: whether this
 * change asks for one at all, as far as the page knows. The server can still
 * ask. */
export function useProof(page: OwnPage | null, isAsked = true): Proof {
  const by =
    !page || page.authenticator
      ? "code"
      : page.password
        ? "password"
        : "service";
  const service = page && by !== "code" ? workingTie(page) : null;
  const [isLeaving, setIsLeaving] = useState(false);
  const [typed, setTyped] = useState("");
  const [error, setError] = useState<string | null>(null);
  // Whether one that was read as standing no longer does. `null` until the page
  // is read.
  const [ranOut, setRanOut] = useState<boolean | null>(null);
  if (ranOut === null && page) {
    setRanOut(isAsked && !proofStands(page));
  }
  const [askedAgain, setAskedAgain] = useState(false);
  const field = useRef<HTMLInputElement>(null);
  const slowed = useSlowed();
  const [isRefusedOnADemo, setIsRefusedOnADemo] = useState(false);
  // A demo refuses the change itself, before any proof.
  const isVisitor = useIsVisitor();
  const needed =
    !isVisitor && (ranOut === true || (isAsked && !page?.proved_until));
  // It was not in the form until the server asked for it.
  useEffect(() => {
    if (askedAgain) {
      field.current?.focus();
    }
  }, [askedAgain]);
  return {
    needed,
    by,
    service,
    isLeaving,
    setIsLeaving,
    typed,
    setTyped: (next) => {
      setTyped(next);
      setError(null);
    },
    error,
    field,
    slowed,
    isRefusedOnADemo,
    ready: () => {
      if (slowed.wait > 0) {
        return false;
      }
      if (needed && by === "service") {
        setIsLeaving(true);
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
    given: () => (needed && by !== "service" ? typed : undefined),
    refused: (refusal) => {
      const { code, message } = refusal;
      if (isDemoRefusal(refusal)) {
        setIsRefusedOnADemo(true);
        return true;
      }
      if (slowed.by(refusal)) {
        setTyped("");
        return true;
      }
      if (code === "proof_needed" || code === "wrong_proof") {
        setRanOut(true);
        setAskedAgain(true);
        setIsLeaving(by === "service");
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
