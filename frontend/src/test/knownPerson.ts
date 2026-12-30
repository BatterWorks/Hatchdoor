import { noteSignedInPerson, takeAppPerson } from "../lib/appPerson";

/** For a test file whose server never says who is signed in: the page knows
 * its person, without which nothing can be edited (#1062). */
export function knowPerson(): void {
  noteSignedInPerson("id-tester");
  takeAppPerson();
}
