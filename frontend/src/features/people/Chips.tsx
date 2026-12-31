/** Some of a few names: one press puts a name in, another takes it out. */
export function Chips({
  label,
  options,
  picked,
  onToggle,
}: {
  label: string;
  options: { id: string; name: string }[];
  /** The IDs that are in. */
  picked: string[];
  onToggle: (id: string) => void;
}) {
  return (
    <div className="choice-chips" role="group" aria-label={label}>
      {options.map(({ id, name }) => (
        <button
          key={id}
          type="button"
          className="choice-chip"
          aria-pressed={picked.includes(id)}
          onClick={() => onToggle(id)}
        >
          {name}
        </button>
      ))}
    </div>
  );
}
