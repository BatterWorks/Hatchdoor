import { useId, useRef, useState, type FormEvent, type ReactNode } from "react";

import { useIsMobile } from "../../hooks/useIsMobile";
import { CONTEXTUAL_HELP } from "../help";
import { CopyLine, SettingsLine } from "../settings";
import {
  ErrorLine,
  FormButtons,
  ManualLink,
  PasswordField,
  ProofField,
  ProvedDialog,
  say,
  SERVICE_PATHS,
  SIGN_IN_PATH,
  useProof,
  useStillHere,
  type OwnPage,
} from "../signing-in";
import { Toggle } from "./Control";
import {
  connectService,
  goStraight,
  type ConnectedService,
  type SecurityReport,
} from "./security";
import { usedBy } from "./words";

/** The outside sign-in service people can use here, or that there is none. */
export function SignInService({
  report: {
    service,
    an_admin_has_a_password: hasPassword,
    public_url: publicUrl,
  },
  page,
  onConnect,
  onOpenPeople,
}: {
  report: SecurityReport;
  page: OwnPage | null;
  onConnect: () => void;
  onOpenPeople: () => void;
}) {
  if (!service) {
    return (
      <SettingsLine
        title="None connected"
        control={
          <button type="button" className="settings-mini" onClick={onConnect}>
            Connect one
          </button>
        }
      >
        With one, such as Pocket ID, Authelia or Keycloak, people can use the
        sign-in they already have for other apps. It lets in only people you
        added here.
      </SettingsLine>
    );
  }
  return (
    <>
      {hasPassword ? null : (
        <p className="settings-notice settings-notice-warn">
          No admin here has a password. If {service.name} stops working, the
          only way back in is the command on the server. An admin can add a
          password on their own page.
        </p>
      )}
      {service.set_on_server ? (
        <OnTheServer service={service} publicUrl={publicUrl} />
      ) : (
        <>
          <SettingsLine title={service.name} control={null}>
            {service.address} · {usedBy(service.people)}
          </SettingsLine>
          <GoingStraight service={service} page={page} />
        </>
      )}
      <RemovalNote name={service.name} onOpenPeople={onOpenPeople} />
    </>
  );
}

/** Whether people see Hatchdoor's own sign-in page. */
function GoingStraight({
  service: { name, direct },
  page,
}: {
  service: ConnectedService;
  page: OwnPage | null;
}) {
  const [isAsking, setIsAsking] = useState(false);
  const title = `Go straight to ${name}`;
  return (
    <>
      <SettingsLine
        title={title}
        control={
          <Toggle
            label={title}
            on={direct}
            onClick={() => {
              say(null);
              setIsAsking(true);
            }}
          />
        }
      >
        Skip Hatchdoor's own sign-in page. The password box stays at{" "}
        {SIGN_IN_PATH}, for the day {name} is down.
      </SettingsLine>
      {isAsking ? (
        <StraightOrNot
          name={name}
          direct={direct}
          page={page}
          onClose={() => setIsAsking(false)}
        />
      ) : null}
    </>
  );
}

function StraightOrNot({
  name,
  direct: directNow,
  page,
  onClose,
}: {
  name: string;
  direct: boolean;
  page: OwnPage | null;
  onClose: () => void;
}) {
  // As it was when the question came up.
  const [direct] = useState(directNow);
  return (
    <ProvedDialog
      className="own-dialog"
      title={
        direct
          ? "Show Hatchdoor's sign-in page again?"
          : `Go straight to ${name}?`
      }
      action={direct ? "Show it" : "Go straight there"}
      isDanger={false}
      page={page}
      run={(proof) => goStraight(!direct, proof)}
      done="Saved."
      onDone={onClose}
      onCancel={onClose}
    >
      {direct ? (
        <p>People then choose between their password and {name}.</p>
      ) : (
        <>
          <p>
            Whoever opens Hatchdoor and isn't signed in goes to {name} at once.
            Someone already signed in there gets in without typing anything.
          </p>
          <p>
            The password box stays at <b>{SIGN_IN_PATH}</b>, for the day {name}{" "}
            is down.
          </p>
        </>
      )}
    </ProvedDialog>
  );
}

function OnTheServer({
  service,
  publicUrl,
}: {
  service: ConnectedService;
  publicUrl?: string;
}) {
  const rows = [
    ["Name", service.name],
    ["Address", service.address],
    ["Client ID", service.client_id],
    ["Client secret", "set"],
    ["Words for a strong sign-in", service.strong_words.join(", ")],
    [
      `Go straight to ${service.name}`,
      service.direct ? `yes, and the password box is at ${SIGN_IN_PATH}` : "no",
    ],
    ["In use", usedBy(service.people)],
  ];
  return (
    <>
      {/* Whoever uses it got past that. */}
      {service.people === 0 ? <PlainAddressNote /> : null}
      <div className="settings-plaque">
        <p className="settings-plaque-head">Set on the server</p>
        <dl>
          {rows.map(([term, value]) => (
            <div className="settings-plaque-row" key={term}>
              <dt>{term}</dt>
              <dd>{value}</dd>
            </div>
          ))}
        </dl>
        <p className="settings-plaque-why">
          These values come from the server's settings file, which always wins.
          To change them, edit that file and restart Hatchdoor.
        </p>
      </div>
      <p className="settings-group-label security-give-label">
        To give to the service
      </p>
      <OurAddresses publicUrl={publicUrl} />
    </>
  );
}

const RemovalNote = ({
  name,
  onOpenPeople,
}: {
  name: string;
  onOpenPeople: () => void;
}) => (
  <p className="settings-row-help security-service-note">
    Removing someone at {name} does not remove them here. Their password and
    agent keys keep working until you remove them under{" "}
    <button type="button" className="settings-link" onClick={onOpenPeople}>
      People and groups
    </button>
    .
  </p>
);

/** The addresses at which people open this Hatchdoor, as far as it knows. */
const origins = (publicUrl?: string): string[] => {
  const known = publicUrl ? [new URL(publicUrl).origin] : [];
  return [...new Set([...known, window.location.origin])];
};

/** Services take an app on the same computer without HTTPS. */
const isPlain = (origin: string) => {
  const { protocol, hostname } = new URL(origin);
  return protocol === "http:" && hostname !== "localhost";
};

const PlainAddressNote = () =>
  isPlain(window.location.origin) ? (
    <p className="settings-notice settings-notice-warn">
      This server's address starts with http://. Pocket ID refuses such an app
      until whoever runs it sets <code>ALLOW_INSECURE_CALLBACK_URLS=true</code>{" "}
      there. You would only find out at the first sign-in.
    </p>
  ) : null;

/** What the service has to know of this Hatchdoor. */
function OurAddresses({ publicUrl }: { publicUrl?: string }) {
  const here = origins(publicUrl);
  return (
    <>
      <Addresses
        title="Where people come back to"
        origins={here}
        path={SERVICE_PATHS.callback}
      />
      <Addresses
        title="Where it tells Hatchdoor that someone signed out"
        origins={here.slice(0, 1)}
        path={SERVICE_PATHS.signedOut}
      />
    </>
  );
}

export function ConnectService({
  report,
  page,
  onOpenPeople,
  onDone,
  onCancel,
}: {
  report: SecurityReport;
  page: OwnPage | null;
  onOpenPeople: () => void;
  onDone: () => void;
  onCancel: () => void;
}) {
  const onPhone = useIsMobile(640);
  const proof = useProof(page);
  const stillHere = useStillHere();
  const [name, setName] = useState("");
  const [address, setAddress] = useState("");
  const [clientId, setClientId] = useState("");
  const [secret, setSecret] = useState("");
  const [words, setWords] = useState(report.shipped_strong_words);
  const [word, setWord] = useState("");
  const [wrong, setWrong] = useState<{
    field?: string;
    message: string;
  } | null>(null);
  const [busy, setBusy] = useState(false);
  const fields = {
    name: useRef<HTMLInputElement>(null),
    address: useRef<HTMLInputElement>(null),
    client_id: useRef<HTMLInputElement>(null),
    client_secret: useRef<HTMLInputElement>(null),
    strong_words: useRef<HTMLInputElement>(null),
  };
  const isField = (field?: string): field is keyof typeof fields =>
    field !== undefined && field in fields;
  const isWrong = (message: string, field?: string) => {
    setWrong({ field, message });
    if (isField(field)) {
      fields[field].current?.focus();
    }
  };
  const at = (field: keyof typeof fields) =>
    wrong?.field === field ? wrong.message : null;
  const shown = name.trim() || "Pocket ID";

  /** The words with the one that is typed and was not added yet. */
  const allWords = () => {
    const typed = word.trim();
    return typed === "" || words.includes(typed) ? words : [...words, typed];
  };
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (busy) {
      return;
    }
    const empty = [
      ["address", address, "Type the address of the service."],
      [
        "client_id",
        clientId,
        "Type the client ID the service shows for Hatchdoor.",
      ],
      [
        "client_secret",
        secret,
        "Type the client secret the service shows for Hatchdoor.",
      ],
    ].find(([, typed]) => typed.trim() === "");
    if (empty) {
      isWrong(empty[2], empty[0]);
      return;
    }
    setWrong(null);
    if (!proof.ready()) {
      return;
    }
    setBusy(true);
    const answer = await connectService({
      name: name.trim(),
      address,
      client_id: clientId,
      client_secret: secret,
      strong_words: allWords(),
      proof: proof.given(),
    });
    setBusy(false);
    if ("refused" in answer) {
      if (!proof.refused(answer.refused)) {
        const { message, field } = answer.refused;
        isWrong(message, field);
      }
      return;
    }
    if (stillHere.current) {
      onDone();
    }
    const connected = answer.report?.service;
    // One that is back at its old address finds its people again.
    const users = connected?.people ?? 0;
    say(
      `${connected?.name ?? shown} is connected. ${usedBy(users)}${users === 0 ? ": each" : ". Each"} person connects their own account.`,
    );
  };
  return (
    <form
      className="settings-form is-page"
      onSubmit={(event) => void submit(event)}
      noValidate
    >
      <p>
        It lets in only people you added here. Everyone connects their own
        account on their own page.{" "}
        <ManualLink to={CONTEXTUAL_HELP.signInService}>
          How to connect one
        </ManualLink>
      </p>
      <PlainAddressNote />
      <p className="settings-group-label">From the service</p>
      <TextField
        label="Name"
        help={`Shown on the button: "Sign in with ${shown}".`}
        placeholder="Pocket ID"
        value={name}
        onChange={setName}
        inputRef={fields.name}
        autoFocus={!onPhone}
        error={at("name")}
      />
      <TextField
        label="Address"
        placeholder="https://id.example.org"
        type="url"
        value={address}
        onChange={setAddress}
        inputRef={fields.address}
        error={at("address")}
      />
      <TextField
        label="Client ID"
        value={clientId}
        onChange={setClientId}
        inputRef={fields.client_id}
        error={at("client_id")}
      />
      <PasswordField
        label="Client secret"
        name="client-secret"
        value={secret}
        onChange={setSecret}
        inputRef={fields.client_secret}
        fresh
        error={at("client_secret")}
        look="settings"
      />
      <p className="settings-group-label">To give to the service</p>
      <OurAddresses publicUrl={report.public_url} />
      <p className="settings-group-label">When Hatchdoor skips its own code</p>
      <p className="settings-row-help security-service-note">
        When the service says someone used a passkey, or a password and a code,
        Hatchdoor asks nothing more. These are the words it may use for that.
        With any other word, Hatchdoor asks for its own code.
      </p>
      <div
        className="choice-chips"
        role="group"
        aria-label="Words for a strong sign-in"
      >
        {words.map((each) => (
          <button
            key={each}
            type="button"
            className="choice-chip is-word"
            aria-label={`Remove ${each}`}
            onClick={() => {
              setWords(words.filter((kept) => kept !== each));
              // The button goes with the word.
              fields.strong_words.current?.focus();
            }}
          >
            {each}
          </button>
        ))}
      </div>
      <div className="security-word">
        <input
          ref={fields.strong_words}
          className="settings-input"
          aria-label="Another word"
          aria-invalid={at("strong_words") !== null || undefined}
          placeholder="Another word"
          autoCapitalize="none"
          autoCorrect="off"
          spellCheck={false}
          value={word}
          onChange={(event) => setWord(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === "Enter" && word.trim() !== "") {
              event.preventDefault();
              setWords(allWords());
              setWord("");
            }
          }}
        />
        <button
          type="button"
          className="settings-btn"
          onClick={() => {
            setWords(allWords());
            setWord("");
          }}
        >
          Add
        </button>
      </div>
      <ErrorLine message={at("strong_words")} />
      <RemovalNote
        name={name.trim() || "the service"}
        onOpenPeople={onOpenPeople}
      />
      <ProofField proof={proof} />
      <ErrorLine
        message={wrong && !isField(wrong.field) ? wrong.message : null}
      />
      <FormButtons
        busy={busy}
        wait={proof.slowed.wait}
        action="Connect"
        onCancel={onCancel}
      />
    </form>
  );
}

const Addresses = ({
  title,
  origins: at,
  path,
}: {
  title: string;
  origins: string[];
  path: string;
}): ReactNode => (
  <div className="settings-field">
    <span className="settings-row-label">{title}</span>
    {at.map((origin) => (
      <CopyLine key={origin} text={`${origin}${path}`} what="address" />
    ))}
  </div>
);

function TextField({
  label,
  help,
  error,
  value,
  onChange,
  inputRef,
  ...input
}: {
  label: string;
  help?: string;
  error: string | null;
  value: string;
  onChange: (value: string) => void;
  inputRef: React.Ref<HTMLInputElement>;
  placeholder?: string;
  type?: "url";
  autoFocus?: boolean;
}) {
  const id = useId();
  const describedBy = [help && `${id}-help`, error && `${id}-error`]
    .filter(Boolean)
    .join(" ");
  return (
    <div className="settings-field">
      <label className="settings-row-label" htmlFor={id}>
        {label}
      </label>
      {help ? (
        <span id={`${id}-help`} className="settings-row-help">
          {help}
        </span>
      ) : null}
      <input
        {...input}
        ref={inputRef}
        id={id}
        className="settings-input"
        autoComplete="off"
        autoCapitalize="none"
        autoCorrect="off"
        spellCheck={false}
        aria-invalid={error !== null || undefined}
        aria-describedby={describedBy || undefined}
        value={value}
        onChange={(event) => onChange(event.target.value)}
      />
      <ErrorLine id={`${id}-error`} message={error} />
    </div>
  );
}
