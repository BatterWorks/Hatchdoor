import { CONTEXTUAL_HELP, ContextualHelpLink, useHelp } from "../features/help";
import { UiButton } from "./ui";

/**
 * Shown when something in front of Hatchdoor, such as a sign-in proxy, keeps
 * refusing the API (#812). Hatchdoor's own
 * sign-in stays one step away: a proxy that strips Hatchdoor's marker
 * header makes Hatchdoor's own refusal look like the proxy's.
 */
export function SignInPrompt({
  onTrySignIn,
  onSignIn,
}: {
  onTrySignIn: () => void;
  onSignIn: () => void;
}) {
  const { openHelp } = useHelp();

  return (
    <div
      className="modal-backdrop sign-in-prompt"
      role="dialog"
      aria-modal="true"
      aria-label="Sign-in may be required"
    >
      <div className="modal-panel">
        <h2>Sign-in may be required</h2>
        <p className="sign-in-prompt-lede">
          Something in front of Hatchdoor refused the request, most likely a
          sign-in page whose session has ended. Trying again leaves this page so
          it can sign you in, then brings you back here.
        </p>
        <div className="modal-actions">
          <UiButton type="button" onClick={onTrySignIn}>
            Try sign-in again
          </UiButton>
          <UiButton type="button" onClick={onSignIn}>
            Sign in to Hatchdoor
          </UiButton>
        </div>
        <p className="sign-in-prompt-help">
          <ContextualHelpLink to={CONTEXTUAL_HELP.signInRequired} />
          <button
            type="button"
            className="help-link"
            onClick={() => openHelp()}
          >
            Help
          </button>
        </p>
      </div>
    </div>
  );
}
