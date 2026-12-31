/** In place of a value that a public demo keeps from its visitors (design
 * system, "Public demo"). */
export const HiddenInDemo = () => (
  <span className="hidden-in-demo">hidden in a demo</span>
);

/** In place of the field for a password or another secret, which a visitor to a
 * public demo has no business typing. */
export const SwitchedOffInput = ({
  id,
  label,
}: {
  id?: string;
  /** Its name, where no `label` element gives it one. */
  label?: string;
}) => (
  <input
    id={id}
    className="settings-input is-switched-off"
    aria-label={label}
    placeholder="switched off in a demo"
    disabled
  />
);
