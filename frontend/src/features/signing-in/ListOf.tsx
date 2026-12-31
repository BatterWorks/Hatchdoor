import { Fragment } from "react";

/** "A, B and C", or with another word before the last. */
export function ListOf({
  names,
  bold = false,
  last = "and",
}: {
  names: string[];
  bold?: boolean;
  last?: "and" | "or";
}) {
  return names.map((name, index) => (
    <Fragment key={index}>
      {index === 0 ? "" : index === names.length - 1 ? ` ${last} ` : ", "}
      {bold ? <b>{name}</b> : name}
    </Fragment>
  ));
}
