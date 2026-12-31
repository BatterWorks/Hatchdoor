import { useState } from "react";

import { HiddenInDemo } from "../../components/HiddenInDemo";
import { isHiddenInDemo, useIsVisitor } from "../../lib/visiting";
import { SettingsLine } from "../settings";
import {
  lastUsed,
  nameOf,
  onDay,
  othersOf,
  placeOf,
  wayIn,
  whereIs,
} from "./deviceWords";
import { ListOf } from "./ListOf";
import {
  endOtherSignIns,
  endSignIn,
  type OwnPage,
  type OwnSignIn,
} from "./ownPage";
import { ProvedDialog } from "./Proof";

/** Every device the person is signed in on. */
export function OwnDevices({
  page,
  onEnd,
}: {
  page: OwnPage;
  onEnd: (signIn: OwnSignIn) => void;
}) {
  const isVisitor = useIsVisitor();
  return (
    <>
      {page.sign_ins.map((signIn) => (
        <SettingsLine
          key={signIn.id}
          title={nameOf(signIn)}
          control={
            signIn.this_device ? (
              <span className="settings-tag">this device</span>
            ) : (
              <button
                type="button"
                className="settings-mini"
                aria-label={`Sign out ${nameOf(signIn)}`}
                onClick={() => onEnd(signIn)}
              >
                Sign out
              </button>
            )
          }
        >
          {signIn.this_device
            ? "You are using it now"
            : `Last used ${lastUsed(signIn.last_used_at)}`}{" "}
          · <Where device={signIn} />
          <br />
          Signed in on {onDay(signIn.signed_in_at)} {wayIn(signIn, page)} ·{" "}
          {signIn.kept && signIn.ends_at
            ? `ends on ${onDay(signIn.ends_at)}`
            : "ends after a day without use"}
        </SettingsLine>
      ))}
      {othersOf(page).length === 0 ? (
        <p className="settings-muted settings-line-empty">
          {isVisitor ? "Signed in nowhere." : "You are signed in nowhere else."}
        </p>
      ) : null}
    </>
  );
}

function Where({ device }: { device: OwnSignIn }) {
  if (!isHiddenInDemo(device, "address")) {
    return whereIs(device);
  }
  const place = placeOf(device);
  return (
    <>
      <HiddenInDemo />
      {place ? `, ${place}` : ""}
    </>
  );
}

export function EndSignIn({
  page,
  signIn,
  onDone,
  onCancel,
  onChangePassword,
}: {
  page: OwnPage;
  signIn: OwnSignIn;
  onDone: () => void;
  onCancel: () => void;
  onChangePassword: () => void;
}) {
  return (
    <ProvedDialog
      title={`Sign out ${nameOf(signIn)}?`}
      action="Sign it out"
      page={page}
      run={async (proof) => {
        const refusal = await endSignIn(signIn.id, proof);
        // Gone meanwhile, which is what was asked for.
        return refusal?.code === "sign_in_not_found" ? null : refusal;
      }}
      done={`${nameOf(signIn)} is signed out.`}
      onDone={onDone}
      onCancel={onCancel}
    >
      <p>It loses your notes at once and needs your sign-in to get back.</p>
      {page.password ? (
        <p>
          Don't know this device? Then someone may have your password.{" "}
          <button
            type="button"
            className="settings-link"
            onClick={onChangePassword}
          >
            Change it
          </button>{" "}
          as well.
        </p>
      ) : null}
    </ProvedDialog>
  );
}

export function EndOtherSignIns({
  page,
  onDone,
  onCancel,
}: {
  page: OwnPage;
  onDone: () => void;
  onCancel: () => void;
}) {
  // As they were when the question came up: they are gone once it is done.
  const [others] = useState(() => othersOf(page).map(nameOf));
  return (
    <ProvedDialog
      title="Sign out everywhere else?"
      action="Sign out everywhere else"
      page={page}
      run={endOtherSignIns}
      done="You are signed out everywhere except here."
      onDone={onDone}
      onCancel={onCancel}
    >
      <p>
        <ListOf names={others} bold /> {others.length > 1 ? "are" : "is"} signed
        out at once. This device stays signed in.
      </p>
      <p>Your agents keep working. To stop one, cancel its key.</p>
    </ProvedDialog>
  );
}
