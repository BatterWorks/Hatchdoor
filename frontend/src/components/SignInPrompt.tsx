import { CONTEXTUAL_HELP, ContextualHelpLink, useHelp } from "../features/help";
import { UiButton } from "./ui";

/**
 * Shown when something in front of Hatchdoor, such as a sign-in proxy, keeps
 * refusing the API (#812). Built from the token prompt's dialog rules. Web
 * token entry stays one step away: a proxy that strips Hatchdoor's marker
 * header makes Hatchdoor's own refusal look like the proxy's.
 */
export function SignInPrompt({
  onTrySignIn,
  onEnterToken,
}: {
  onTrySignIn: () => void;
  onEnterToken: () => void;
}) {
  const { openHelp } = useHelp();

  return (
    <div
      className="modal-backdrop token-prompt"
      role="dialog"
      aria-modal="true"
      aria-label="Sign-in may be required"
    >
      <div className="modal-panel">
        <h2>Sign-in may be required</h2>
        <p className="token-prompt-lede">
          Something in front of Hatchdoor refused the request, most likely a
          sign-in page whose session has ended. Trying again leaves this page so
          it can sign you in, then brings you back here.
        </p>
        <div className="modal-actions">
          <UiButton type="button" onClick={onTrySignIn}>
            Try sign-in again
          </UiButton>
          <UiButton type="button" onClick={onEnterToken}>
            Enter web token
          </UiButton>
        </div>
        <p className="token-prompt-help">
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
