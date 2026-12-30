import { useEffect, useRef, type RefObject } from "react";

/** Whether the piece that asks is still on screen. A form does not move a
 * reader who went elsewhere before its answer came. */
export function useStillHere(): RefObject<boolean> {
  const here = useRef(false);
  useEffect(() => {
    here.current = true;
    return () => {
      here.current = false;
    };
  }, []);
  return here;
}
