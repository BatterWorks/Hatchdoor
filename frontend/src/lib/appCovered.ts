/** Whether the sign-in page is over the app, which stays mounted under it,
 * hidden, for an edit that is not saved (`App.tsx`). What listens
 * for keys on the whole document has to stand back then. */
export const isAppCovered = () =>
  document.querySelector(".app-under-sign-in.is-hidden") !== null;
