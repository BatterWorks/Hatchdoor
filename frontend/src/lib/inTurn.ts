/** How long one may keep the next waiting. The app gives up on a server that
 * does not answer after 15 seconds, but not on an answer that stops halfway. */
const PATIENCE_MS = 30_000;

/** When `task` ended, well or not, or the patience with it did. */
function settled(task: Promise<unknown>): Promise<unknown> {
  return new Promise((resolve) => {
    const timer = setTimeout(resolve, PATIENCE_MS);
    void task
      .catch(() => undefined)
      .then(() => {
        clearTimeout(timer);
        resolve(undefined);
      });
  });
}

/** A queue: it runs what it is given one after the other, in the order it was
 * asked, so a change made while the one before it is still being saved is
 * neither lost nor worked out from what that one is about to move. */
export function createQueue() {
  let last: Promise<unknown> = Promise.resolve();
  return <T>(task: () => Promise<T>): Promise<T> => {
    const before = last;
    const mine = before.then(task);
    last = before.then(() => settled(mine));
    return mine;
  };
}
