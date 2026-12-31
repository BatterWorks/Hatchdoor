import { HiddenInDemo } from "../../components/HiddenInDemo";
import { isHiddenInDemo } from "../../lib/visiting";
import { joinNames, type HomeFolders } from "../signing-in";
import { CopyLine } from "./CopyLine";

/** What an admin does about a server with no place for home folders. */
export function NoHomeFolders({ homeFolders }: { homeFolders: HomeFolders }) {
  const { to_add: toAdd, in_the_way: inTheWay = [] } = homeFolders;
  if (inTheWay.length > 0) {
    const names = joinNames(inTheWay.map(({ name }) => name));
    return (
      <p>
        {inTheWay.length === 1
          ? `The Vault ${names} is where the home folders go, so nobody can have one yet. Disconnect it, or move its folder.`
          : `The Vaults ${names} are where the home folders go, so nobody can have one yet. Disconnect them, or move their folders.`}
      </p>
    );
  }
  if (isHiddenInDemo(homeFolders, "to_add")) {
    return (
      <p>
        One line is missing in the server's setup file: <HiddenInDemo />
      </p>
    );
  }
  if (!toAdd) {
    return null;
  }
  return (
    <>
      <p>
        Add this line under <code>volumes</code> in the server's setup file
        {toAdd.variable ? "" : ", then restart Hatchdoor"}:
      </p>
      <CopyLine text={toAdd.volume} what="line" />
      {toAdd.variable ? (
        <>
          <p>
            And this one under <code>environment</code>, then restart Hatchdoor:
          </p>
          <CopyLine text={toAdd.variable} what="line" />
        </>
      ) : null}
    </>
  );
}
