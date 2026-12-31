import { CONTEXTUAL_HELP } from "../help";
import { AccessPage, ManualLink } from "./AccessBox";

/** Plain HTTP `from` outside the home network, or from everywhere with "HTTPS
 * only" on (ADR-58): the server refuses everything, so there is nothing to sign
 * in to at this address. `needs_https_page` in src/handlers/spa.rs says the same
 * to a browser without scripts. */
export function HttpsNeededPage({ from }: { from: "outside" | "everywhere" }) {
  return (
    <AccessPage title="Hatchdoor won't sign you in here">
      {from === "outside" ? (
        <>
          <p className="access-text">
            You are reaching it from outside its home network, and the
            connection isn't encrypted. Someone in between could read your
            password.
          </p>
          <p className="access-text">
            Use the address that starts with <b>https://</b>, if you were given
            one. At home, this address keeps working. If you run this Hatchdoor,
            the manual shows how to add encryption (HTTPS).
          </p>
        </>
      ) : (
        <>
          <p className="access-text">
            This Hatchdoor takes encrypted connections only, at home too, and
            this one isn't encrypted. Someone in between could read your
            password.
          </p>
          <p className="access-text">
            Use the address that starts with <b>https://</b>. If you run this
            Hatchdoor, the manual shows how to set up encryption (HTTPS).
          </p>
        </>
      )}
      <p>
        <ManualLink to={CONTEXTUAL_HELP.addHttps}>How to add HTTPS</ManualLink>
      </p>
    </AccessPage>
  );
}
