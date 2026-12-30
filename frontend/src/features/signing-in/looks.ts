/** The class names of the pieces a person signs in with, in the sign-in box
 * and on a Settings page. */
export const LOOKS = {
  access: {
    field: "field",
    label: "field-label",
    input: "field-input",
    hint: "access-hint",
    link: "help-link",
    copy: "help-link",
    button: "ui-button access-submit",
  },
  settings: {
    field: "settings-field",
    label: "settings-row-label",
    input: "settings-input",
    hint: "settings-row-help",
    link: "settings-link",
    copy: "settings-mini",
    button: "settings-btn",
  },
};
export type Look = keyof typeof LOOKS;
