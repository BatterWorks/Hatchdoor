import { useEffect, useLayoutEffect, useRef } from "react";
import { createPortal } from "react-dom";

import { UiButton } from "../../components/ui";
import type { GrantLevel, GroupGrant } from "../../types";
import { LEVELS } from "./vaultAccess";

const GAP = 4;
const EDGE = 8;

/** The three choices of a pressed square. It hangs from the page's body and
 * follows its square, so the sideways table cannot cut it off. */
export function SquareMenu({
  square,
  who,
  vaultName,
  level,
  group,
  onPick,
  onClose,
}: {
  square: HTMLElement;
  who: string;
  vaultName: string;
  /** What their own grant gives. */
  level: GrantLevel | null;
  /** The group that lets them in too. */
  group?: GroupGrant;
  onPick: (level: GrantLevel | null) => void;
  /** `toSquare`: whether the focus goes back to the square. */
  onClose: (toSquare: boolean) => void;
}) {
  const menu = useRef<HTMLDivElement>(null);
  const close = useRef(onClose);
  useEffect(() => {
    close.current = onClose;
  });

  useLayoutEffect(() => {
    const place = () => {
      const box = menu.current;
      if (!box) {
        return;
      }
      const at = square.getBoundingClientRect();
      const { offsetWidth: width, offsetHeight: height } = box;
      const left = at.left + at.width / 2 - width / 2;
      box.style.left = `${Math.max(EDGE, Math.min(left, window.innerWidth - width - EDGE))}px`;
      const below = at.bottom + GAP;
      const fits = below + height <= window.innerHeight - EDGE;
      const above = Math.min(
        at.top - height - GAP,
        window.innerHeight - height - EDGE,
      );
      box.style.top = `${fits ? below : Math.max(EDGE, above)}px`;
    };
    place();
    window.addEventListener("scroll", place, true);
    window.addEventListener("resize", place);
    return () => {
      window.removeEventListener("scroll", place, true);
      window.removeEventListener("resize", place);
    };
  }, [square]);

  // A menu takes the focus when it opens and moves it with the arrows.
  useEffect(() => {
    const items = Array.from(
      menu.current?.querySelectorAll<HTMLButtonElement>("button") ?? [],
    );
    const checked = items.find(
      (item) => item.getAttribute("aria-checked") === "true",
    );
    (checked ?? items[0]).focus({ preventScroll: true });
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape" || event.key === "Tab") {
        event.preventDefault();
        close.current(true);
        return;
      }
      const step =
        event.key === "ArrowDown" ? 1 : event.key === "ArrowUp" ? -1 : 0;
      const index = items.indexOf(document.activeElement as HTMLButtonElement);
      if (step !== 0 && index !== -1) {
        event.preventDefault();
        items[(index + step + items.length) % items.length].focus();
      }
    };
    const onPointerDown = ({ target }: PointerEvent) => {
      // A press on its own square closes it by itself.
      if (
        target instanceof Node &&
        !menu.current?.contains(target) &&
        !square.contains(target)
      ) {
        close.current(false);
      }
    };
    document.addEventListener("keydown", onKeyDown);
    document.addEventListener("pointerdown", onPointerDown);
    return () => {
      document.removeEventListener("keydown", onKeyDown);
      document.removeEventListener("pointerdown", onPointerDown);
    };
  }, [square]);

  const choices: [GrantLevel | null, string][] = [
    [null, group ? `Only through ${group.name}` : "No access"],
    ["read", LEVELS.read],
    ["read_write", LEVELS.read_write],
  ];
  return createPortal(
    <div className="access-menu" ref={menu}>
      <div
        className="topbar-menu"
        role="menu"
        data-open="true"
        aria-label={`${who} in ${vaultName}`}
      >
        <p className="access-menu-words">
          <b>{who}</b> in {vaultName}
        </p>
        {choices.map(([choice, words]) => (
          <UiButton
            key={words}
            className="close-note theme-menu-item"
            role="menuitemradio"
            aria-checked={choice === level}
            onClick={() => onPick(choice)}
          >
            {words}
          </UiButton>
        ))}
        {group ? (
          <p className="access-menu-words">
            Also gets {LEVELS[group.level].toLowerCase()} through {group.name}.
            The higher one counts.
          </p>
        ) : null}
      </div>
    </div>,
    document.body,
  );
}
