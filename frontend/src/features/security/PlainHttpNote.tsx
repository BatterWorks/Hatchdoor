import { CONTEXTUAL_HELP } from "../help";
import { ManualLink } from "../signing-in";

/** Stands on the admins' pages about people for as long as this browser
 * reached a shared server without encryption. */
export function PlainHttpNote() {
  if (window.location.protocol !== "http:") {
    return null;
  }
  return (
    <div className="settings-notice settings-notice-warn">
      Connections to this server aren't encrypted. On your home network that
      works, but someone on it could read a password or a note on the way. From
      outside, Hatchdoor refuses it.{" "}
      <ManualLink to={CONTEXTUAL_HELP.addHttps}>How to add HTTPS</ManualLink>
    </div>
  );
}
