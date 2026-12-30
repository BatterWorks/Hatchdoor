import { useCallback, useState } from "react";

import type { LeaveSaveAnswer } from "../app/LeaveGuard";

/** The answer of the save a page started itself, for as long as that save runs,
 * and the call that takes one in. `LeaveGuard` holds a move until it answers
 * (#973). */
export function useRunningSave() {
  const [runningSave, setRunningSave] =
    useState<Promise<LeaveSaveAnswer> | null>(null);
  const trackSave = useCallback(
    <Answer extends LeaveSaveAnswer>(save: Promise<Answer>) => {
      setRunningSave(save);
      const ended = () =>
        setRunningSave((latest) => (latest === save ? null : latest));
      save.then(ended, ended);
      return save;
    },
    [],
  );
  return [runningSave, trackSave] as const;
}
