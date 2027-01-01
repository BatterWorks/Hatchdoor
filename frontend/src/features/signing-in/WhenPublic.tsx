import { Fragment, type ReactNode } from "react";

import { capital, partsOf, type PublicTime } from "./publicTime";

/** When this server was a public demo, inside a sentence, with the days and
 * hours in bold. */
export const WhenPublic = ({
  time,
  isFirst = false,
}: {
  time: PublicTime;
  /** Whether the sentence begins with it. */
  isFirst?: boolean;
}): ReactNode =>
  partsOf(time).map(({ text, isWhen }, index) => (
    <Fragment key={index}>
      {isWhen ? <b>{text}</b> : isFirst && index === 0 ? capital(text) : text}
    </Fragment>
  ));
