/** The title of a person's own page in Settings, and of the way back to it. */
export const YOUR_PAGE = "Your sign-in and agent keys";

/** What is open on that page, in the address as `?page=you&open=...`, so Back
 * and a reload work as they do for every Settings page. `key` is the page of
 * the key named in `&key=...`. */
export const PARTS = [
  "sign-in",
  "devices",
  "password",
  "new-phone",
  "no-code",
  "keys",
  "new-key",
  "key",
] as const;
export type Part = (typeof PARTS)[number];

/** The address of the form that changes the password. */
export const CHANGE_PASSWORD = "/settings?page=you&open=password";
/** The address of the form that moves the codes to another phone. */
export const NEW_PHONE = "/settings?page=you&open=new-phone";
/** The address of the reader's own agent keys. */
export const OWN_KEYS = "/settings?page=you&open=keys";

/** The address of the Public demo page, an admin's. */
export const PUBLIC_DEMO = "/settings?page=security&open=demo";

const KEY_PARTS: Part[] = ["keys", "new-key", "key"];

/** Whether an address is one of the pages that "That wasn't me" leads to. */
export function isAStep(address: string): boolean {
  const { pathname, searchParams } = new URL(address, window.location.origin);
  return (
    address === CHANGE_PASSWORD ||
    (pathname === "/settings" &&
      searchParams.get("page") === "you" &&
      KEY_PARTS.some((part) => part === searchParams.get("open")))
  );
}
