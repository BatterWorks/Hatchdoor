import { Fragment } from "react";

/** "A, B and C". */
export function ListOf({
  names,
  bold = false,
}: {
  names: string[];
  bold?: boolean;
}) {
  return names.map((name, index) => (
    <Fragment key={index}>
      {index === 0 ? "" : index === names.length - 1 ? " and " : ", "}
      {bold ? <b>{name}</b> : name}
    </Fragment>
  ));
}
