import { useId, useRef, useState, type FormEvent, type ReactNode } from "react";

import { HiddenInDemo } from "../../components/HiddenInDemo";
import { useIsMobile } from "../../hooks/useIsMobile";
import { isHiddenInDemo } from "../../lib/visiting";
import { CONTEXTUAL_HELP } from "../help";
import { SettingsLine } from "../settings";
import {
  ErrorLine,
  FormButtons,
  ManualLink,
  ProofField,
  ProvedDialog,
  say,
  useProof,
  useStillHere,
  type OwnPage,
} from "../signing-in";
import { Control, Toggle } from "./Control";
import {
  cameThroughProxy,
  HTTPS_ONLY,
  isHiddenValue,
  isLocked,
  isOn,
  saveSecurity,
  TRUSTED_PROXY,
  valueOf,
  type SeenArrival,
  type SecurityReport,
} from "./security";

/** Where Hatchdoor sees the reader come from, the proxy it believes about
 * that, and whether it takes plain HTTP at all. */
export function HowPeopleReach({
  report,
  page,
  onProxy,
}: {
  report: SecurityReport;
  page: OwnPage | null;
  onProxy: () => void;
}) {
  const [isAsking, setIsAsking] = useState(false);
  const { arrival } = report;
  const named = isHiddenValue(report, TRUSTED_PROXY) ? (
    <HiddenInDemo />
  ) : (
    valueOf(report, TRUSTED_PROXY)
  );
  const seen = <SeenProxy arrival={arrival} />;
  const httpsOnly = isOn(report, HTTPS_ONLY);
  const isBehindUnnamedProxy =
    cameThroughProxy(arrival) && !arrival.proxy_is_named;
  return (
    <>
      <SettingsLine title="Where you come from" control={null}>
        <WhereFrom arrival={arrival} />
      </SettingsLine>
      <SettingsLine
        title="Trusted proxy"
        control={
          <Control isLocked={isLocked(report, TRUSTED_PROXY)}>
            <button
              type="button"
              className="settings-mini"
              aria-label={named ? "Change the trusted proxy" : undefined}
              onClick={onProxy}
            >
              {named ? "Change" : "Name it"}
            </button>
          </Control>
        }
      >
        {named && isBehindUnnamedProxy ? (
          <>
            <span className="vault-slot-condition vault-tier-warn">
              wrong address
            </span>{" "}
            You named <b>{named}</b>, but requests come through {seen}.
          </>
        ) : named ? (
          <>
            <b>{named}</b>. Hatchdoor believes what it says about where visitors
            come from.
          </>
        ) : isBehindUnnamedProxy ? (
          <>
            None named. Requests come through {seen}
            {arrival.claimed_address
              ? `, which says you are at ${arrival.claimed_address}`
              : ""}
            . If that is your proxy, name it.
          </>
        ) : (
          "None named, and none seen in front of this server."
        )}
      </SettingsLine>
      <SettingsLine
        title="HTTPS only"
        control={
          <Control isLocked={isLocked(report, HTTPS_ONLY)}>
            <Toggle
              label="HTTPS only"
              on={httpsOnly}
              // The server refuses it too.
              disabled={!httpsOnly && !arrival.https}
              onClick={() => {
                say(null);
                setIsAsking(true);
              }}
            />
          </Control>
        }
      >
        {httpsOnly ? (
          "Anything without encryption is refused, at home too."
        ) : arrival.https ? (
          "Off. Without encryption, Hatchdoor lets people in from home only."
        ) : isBehindUnnamedProxy ? (
          "Hatchdoor can't see yet whether you use HTTPS. Name the proxy first."
        ) : (
          <>
            To turn this on, open Hatchdoor at its https:// address first. That
            way you can't lock yourself out.{" "}
            <ManualLink to={CONTEXTUAL_HELP.addHttps}>
              How to add HTTPS
            </ManualLink>
          </>
        )}
      </SettingsLine>
      {isAsking ? (
        <HttpsOnly
          turnsOn={!httpsOnly}
          page={page}
          onClose={() => setIsAsking(false)}
        />
      ) : null}
    </>
  );
}

/** The address of the program in front of Hatchdoor. */
const SeenProxy = ({ arrival }: { arrival: SeenArrival }) =>
  isHiddenInDemo(arrival, "proxy") ? <HiddenInDemo /> : <b>{arrival.proxy}</b>;

function WhereFrom({ arrival }: { arrival: SeenArrival }): ReactNode {
  const { address, at_home, https, proxy_is_named } = arrival;
  const proxy = cameThroughProxy(arrival);
  const isUnnamed = proxy && !proxy_is_named;
  // A visitor to a demo gets the address such a program passes on instead.
  if (isUnnamed && (arrival.proxy || !address)) {
    return (
      <>
        <SeenProxy arrival={arrival} />. That is a program in front of
        Hatchdoor, not your device.
      </>
    );
  }
  if (!address) {
    return proxy
      ? "Your proxy did not say. Make it pass on the visitor's address, in X-Forwarded-For."
      : "Hatchdoor can't see it.";
  }
  return (
    <>
      <b>{address}</b>, {at_home ? "at home" : "from outside"}
      {/* Hatchdoor believes no program that nobody named about this. */}
      {isUnnamed ? "" : https ? ", over HTTPS" : ", without encryption (http)"}.
      {proxy ? " Your proxy reported this." : ""} If this isn't your device, the
      proxy below is wrong or missing.
    </>
  );
}

function HttpsOnly({
  turnsOn: turnsOnNow,
  page,
  onClose,
}: {
  turnsOn: boolean;
  page: OwnPage | null;
  onClose: () => void;
}) {
  // As it was when the question came up.
  const [turnsOn] = useState(turnsOnNow);
  const run = async (proof?: string) => {
    const saved = await saveSecurity({ [HTTPS_ONLY]: String(turnsOn) }, proof);
    return "refused" in saved ? saved.refused : null;
  };
  return turnsOn ? (
    <ProvedDialog
      className="own-dialog"
      title="Refuse everything without encryption?"
      action="Turn on HTTPS only"
      isDanger={false}
      page={page}
      run={run}
      done="Hatchdoor now refuses anything without encryption."
      onDone={onClose}
      onCancel={onClose}
    >
      <p>
        The plain address on your home network stops working, for people and for
        agents. Everyone uses the https:// address from now on.
      </p>
      <p>
        If that address ever breaks, you can still get in from a browser on the
        server itself.
      </p>
    </ProvedDialog>
  ) : (
    <ProvedDialog
      className="own-dialog"
      title="Allow the plain address at home again?"
      action="Allow it"
      isDanger={false}
      page={page}
      run={run}
      done="The plain address works at home again."
      onDone={onClose}
      onCancel={onClose}
    >
      <p>
        People and agents on your home network may then connect without
        encryption. From outside it stays refused.
      </p>
    </ProvedDialog>
  );
}

/** What to say once the proxy is `named`, by how this browser is seen then. */
function afterNaming(named: string, arrival?: SeenArrival): string {
  if (named === "") {
    return "No proxy is named any more.";
  }
  if (!arrival) {
    return "Saved.";
  }
  const { proxy, proxy_is_named, address } = arrival;
  if (proxy && !proxy_is_named) {
    return `Saved, but requests come through ${proxy}, not ${named}. Hatchdoor still can't see where you really are.`;
  }
  return address
    ? `Hatchdoor now sees you at ${address}. Is that your device? Then it's right.`
    : "Saved, but the proxy doesn't say where you are. Make it pass on the visitor's address, in X-Forwarded-For.";
}

export function NameProxy({
  named,
  isHidden = false,
  arrival,
  page,
  onDone,
  onCancel,
}: {
  named: string;
  /** Whether a public demo keeps the address, and what is known of it, from
   * this reader. */
  isHidden?: boolean;
  arrival: SeenArrival;
  page: OwnPage | null;
  onDone: () => void;
  onCancel: () => void;
}) {
  const id = useId();
  const onPhone = useIsMobile(640);
  const field = useRef<HTMLInputElement>(null);
  const proof = useProof(page);
  const stillHere = useStillHere();
  const [address, setAddress] = useState(named);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const wanted = address.trim();
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (busy) {
      return;
    }
    // A visitor to a demo has no field to change it in, and the server says no.
    if (wanted === named && !isHidden) {
      onCancel();
      return;
    }
    setError(null);
    if (!proof.ready()) {
      return;
    }
    setBusy(true);
    const saved = await saveSecurity(
      { [TRUSTED_PROXY]: wanted },
      proof.given(),
    );
    setBusy(false);
    if ("refused" in saved) {
      if (!proof.refused(saved.refused)) {
        setError(saved.refused.message);
        field.current?.focus();
      }
      return;
    }
    if (stillHere.current) {
      onDone();
    }
    say(afterNaming(wanted, saved.report?.arrival));
  };
  const seen = arrival.proxy;
  return (
    <form
      className="settings-form is-page"
      onSubmit={(event) => void submit(event)}
      noValidate
    >
      <p>
        If a program in front of Hatchdoor adds HTTPS, such as Caddy, Nginx
        Proxy Manager or a tunnel, give its address. Hatchdoor then believes
        what that program says about where a visitor comes from, and nobody
        else.
      </p>
      {isHidden ? (
        <div className="settings-field">
          <span className="settings-row-label">Address of the proxy</span>
          <span>
            <HiddenInDemo />
          </span>
        </div>
      ) : (
        <div className="settings-field">
          <label className="settings-row-label" htmlFor={id}>
            Address of the proxy
          </label>
          <span id={`${id}-help`} className="settings-row-help">
            As Hatchdoor sees it. Leave it empty if there is none.
          </span>
          <input
            ref={field}
            id={id}
            className="settings-input"
            type="text"
            placeholder="172.20.0.2"
            autoFocus={!onPhone}
            autoComplete="off"
            autoCapitalize="none"
            autoCorrect="off"
            spellCheck={false}
            aria-invalid={error !== null || undefined}
            aria-describedby={`${error ? `${id}-error ` : ""}${id}-help`}
            value={address}
            onChange={(event) => {
              setAddress(event.target.value);
              setError(null);
            }}
          />
          <ErrorLine id={`${id}-error`} message={error} />
          <span className="settings-row-help">
            {seen ? (
              <>
                Your own request came through <b>{seen}</b>.{" "}
                {seen === wanted ? null : (
                  <button
                    type="button"
                    className="settings-link"
                    onClick={() => {
                      setAddress(seen);
                      setError(null);
                    }}
                  >
                    Use that one
                  </button>
                )}
              </>
            ) : (
              "Your own request came straight from your device, so there seems to be no proxy."
            )}
          </span>
          {wanted.includes("/") ? (
            <span className="settings-row-help">
              This is a range, so Hatchdoor believes every program in it. Let
              only the proxy reach Hatchdoor's port.
            </span>
          ) : null}
          {/* What counts as HTTPS changes with the name, and with it the cookie
            that a sign-in is in. */}
          {wanted === named ? null : (
            <span className="settings-row-help">
              People at an https:// address may have to sign in once more after
              this.
            </span>
          )}
        </div>
      )}
      <ProofField proof={proof} />
      <FormButtons
        busy={busy}
        wait={proof.slowed.wait}
        isRefusedOnADemo={proof.isRefusedOnADemo}
        action="Save"
        onCancel={onCancel}
      />
    </form>
  );
}
