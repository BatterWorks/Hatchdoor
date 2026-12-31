import { useEffect, useRef, useState, type FormEvent } from "react";
import { useNavigate } from "react-router-dom";

import { CONTEXTUAL_HELP } from "../help";
import {
  AccessError,
  AccessPage,
  ManualLink,
  PasswordField,
  SubmitButton,
} from "./AccessBox";
import { forgetOldToken, keptOldToken, tradeOldToken } from "./signInApi";
import { useSlowed } from "./useSlowed";

/** Nobody has set this Hatchdoor up since its update from 2.x. Whoever knows
 * the access token of before gets the setup page, and a browser that still
 * holds it goes there by itself (ADR-59). */
export function UpdatedPage({ onDeadToken }: { onDeadToken: () => void }) {
  const navigate = useNavigate();
  const [trying, setTrying] = useState(() => keptOldToken() !== null);
  const [token, setToken] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const slowed = useSlowed();
  const field = useRef<HTMLInputElement>(null);

  /** Why it did not open the setup, or `null` when the page changes. */
  const open = async (given: string) => {
    const traded = await tradeOldToken(given);
    if (!traded.refused) {
      void navigate(`/setup#${traded.code}`, { replace: true });
      return null;
    }
    const { refused } = traded;
    if (refused.code === "old_token_dead") {
      forgetOldToken();
      onDeadToken();
      return null;
    }
    return refused;
  };

  const began = useRef(false);
  useEffect(() => {
    const kept = keptOldToken();
    // React runs an effect twice while developing, and one try is enough.
    if (kept === null || began.current) {
      return;
    }
    began.current = true;
    void open(kept).then((refused) => {
      if (refused) {
        if (refused.code === "wrong_old_token") {
          forgetOldToken();
        }
        slowed.by(refused);
        setTrying(false);
      }
    });
  });

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (busy || slowed.wait > 0) {
      return;
    }
    if (token.trim() === "") {
      setError("Type the old access token first.");
      field.current?.focus();
      return;
    }
    setError(null);
    setBusy(true);
    const refused = await open(token);
    setBusy(false);
    if (refused && !slowed.by(refused)) {
      setError(refused.message);
      field.current?.focus();
    }
  };

  if (trying) {
    return <div className="access-page" aria-busy="true" />;
  }
  return (
    <AccessPage title="Hatchdoor was updated">
      <p className="access-text">
        Everyone now signs in with a name of their own. The person who runs the
        server goes first.
      </p>
      <p className="access-text">
        Is that you? Type the access token you used until now, and the setup
        page opens.
      </p>
      <form onSubmit={(event) => void submit(event)} noValidate>
        <AccessError message={error} slowed={slowed} />
        <PasswordField
          label="Old access token"
          name="old-access-token"
          autoComplete="off"
          value={token}
          onChange={setToken}
          inputRef={field}
        />
        <SubmitButton busy={busy} wait={slowed.wait}>
          Open the setup page
        </SubmitButton>
      </form>
      <p>
        <ManualLink to={CONTEXTUAL_HELP.oldWebToken}>
          Where do I find my token?
        </ManualLink>
      </p>
    </AccessPage>
  );
}
