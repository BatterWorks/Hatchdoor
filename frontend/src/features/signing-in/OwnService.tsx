import { useState } from "react";

import { Pill } from "../agent-keys";
import {
  SettingsLine,
  UnsavedAreLost,
  useHasUnsavedSettings,
} from "../settings";
import { nameOf, othersOf, tieName } from "./deviceWords";
import { joinNames } from "./joinNames";
import { untie, type OwnPage, type OwnTie } from "./ownPage";
import { ProvedDialog } from "./Proof";
import { leaveToTie, type TripFailure } from "./serviceTrip";

/** The reader's account at the outside sign-in service, or the way to connect
 * one. */
export function OwnServiceLines({
  page: { tie, sign_in_service: service, password },
  onTie,
  onUntie,
}: {
  page: OwnPage;
  onTie: () => void;
  onUntie: () => void;
}) {
  const remove = tie ? (
    <button
      type="button"
      className="settings-mini"
      aria-label={`Remove ${tie.service}`}
      onClick={onUntie}
    >
      Remove
    </button>
  ) : null;
  return (
    <>
      {tie?.waiting ? (
        <SettingsLine title={tieName(tie)} control={remove}>
          <Pill>waiting</Pill> {tie.service} is no longer connected to this
          server, so this opens nothing for now.
        </SettingsLine>
      ) : tie ? (
        <SettingsLine title={tieName(tie)} control={password ? remove : null}>
          Your account there also lets you in here.
          {password ? null : " It is your only way in, so it can't be removed."}
        </SettingsLine>
      ) : null}
      {service && (!tie || tie.waiting) ? (
        <SettingsLine
          title={service}
          control={
            <button
              type="button"
              className="settings-mini"
              aria-label={`Connect ${service}`}
              onClick={onTie}
            >
              Connect
            </button>
          }
        >
          Sign in here with the account you use for your other apps.
        </SettingsLine>
      ) : null}
    </>
  );
}

export function ConnectAccount({
  page,
  service,
  failure = null,
  onClose,
}: {
  page: OwnPage;
  service: string;
  /** Why the trip that just ended connected nothing. */
  failure?: TripFailure | null;
  onClose: () => void;
}) {
  const account = `your ${service} account`;
  const hasUnsaved = useHasUnsavedSettings();
  return (
    <ProvedDialog
      title={`Connect ${service}`}
      action={`Go to ${service}`}
      isDanger={false}
      page={page}
      // Still signed in there with somebody else's account, they would come
      // back with the same one.
      run={(proof) => leaveToTie(failure?.taken ?? false, proof)}
      // Only somebody who came back without connecting anything sees this end.
      done={null}
      onDone={onClose}
      onCancel={onClose}
      className="own-dialog"
    >
      <p>
        You sign in at {service} and come straight back. After that,{" "}
        {page.password
          ? `your password and ${account} both let you in.`
          : `${account} lets you in.`}
      </p>
      {page.tie?.waiting ? (
        <p>It replaces {page.tie.service}, which this server no longer uses.</p>
      ) : null}
      {hasUnsaved ? <UnsavedAreLost /> : null}
      {failure ? (
        <p className="settings-notice settings-notice-warn" role="alert">
          {failure.message}
        </p>
      ) : null}
    </ProvedDialog>
  );
}

/** The devices that a way in takes along when it goes. */
export const SignedOutWithIt = ({
  devices,
  came,
}: {
  /** Their names. */
  devices: string[];
  came: "through" | "with";
}) =>
  devices.length > 0 ? (
    <p>
      {devices.length === 1
        ? `This device came in ${came} it and is signed out: `
        : `These devices came in ${came} it and are signed out: `}
      <b>{joinNames(devices)}</b>.
    </p>
  ) : null;

export function RemoveAccount({
  page,
  tie: tieNow,
  onDone,
  onCancel,
}: {
  page: OwnPage;
  tie: OwnTie;
  onDone: () => void;
  onCancel: () => void;
}) {
  // As they were when the question came up.
  const [{ service, waiting }] = useState(tieNow);
  const [signedOut] = useState(() =>
    waiting
      ? []
      : othersOf(page)
          .filter((signIn) => signIn.way_in === "service")
          .map(nameOf),
  );
  return (
    <ProvedDialog
      title={`Remove ${service}?`}
      action="Remove it"
      page={page}
      run={untie}
      done={`${service} is removed.`}
      onDone={onDone}
      onCancel={onCancel}
      className="own-dialog"
    >
      {waiting ? (
        <p>
          Nothing changes today, because {service} is no longer connected to
          this server. If it ever comes back, you connect it again yourself.
        </p>
      ) : (
        <p>
          You can no longer sign in with {service}. Your password keeps working.
        </p>
      )}
      <SignedOutWithIt devices={signedOut} came="through" />
    </ProvedDialog>
  );
}
