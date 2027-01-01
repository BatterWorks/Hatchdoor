---
tags: [type/reference, topic/http-api]
---

# HTTP API reference

Every HTTP endpoint Hatchdoor exposes, grouped by area. For setup steps, see [[How to deploy Hatchdoor with an agent]] or [[Install Hatchdoor with Docker Compose]].

All request and response bodies are JSON unless noted. Errors from the `/api/v1/vaults/...` group share one shape:

```json
{ "code": "vault_not_found", "message": "...", "vault_id": "...", "retryable": false }
```

`vault_id` is omitted when an error is not about one specific Vault.

## Auth model

**Plain HTTP from outside the home network** gets `403` on every route, before any other check: `{"code": "https_needed", "error"}` with the header `X-Hatchdoor-Https: required` (`required-everywhere` while `HATCHDOOR_HTTPS_ONLY` is on), a JSON-RPC error with code `-32000` on `/mcp`, and a page for a browser that opens an address. With `HATCHDOOR_HTTPS_ONLY` on, so does plain HTTP from home. The app's own files and the open pages of the manual still answer, as to a caller without a sign-in. A demo takes plain HTTP from everywhere while that setting is off. See [[The security model#HTTPS]].

| Surface | Auth |
| --- | --- |
| `/health`, `/ready`, `/api/startup-status` | None, always |
| `/docs/*`, `/llms.txt` | None, always, demo mode included. A private manual page needs a sign-in |
| `/api/v1/session`, `/api/v1/setup*`, `/api/v1/invite*`, `/api/v1/reset*`, `/api/v1/sign-in`, `/api/v1/sign-in-service/*`, `/api/v1/sign-out`, `/auth/signed-out` | None: they are how a caller gets a sign-in, see [[#Signing in]]. On a demo, see [[#In demo mode]] |
| `/api/v1/me*` | A sign-in, see [[#Your own sign-in]] and [[#Agent keys]]. On a demo, see [[#In demo mode]] |
| `/api/v1/people*` | A sign-in, and for every change an admin's, see [[#People]]. On a demo, see [[#In demo mode]] |
| `/api/model/*` | An admin's sign-in, otherwise `403 not_an_admin`. **Absent (`404`) in demo mode** |
| `/api/settings*`, `/api/v1/security*` | An admin's sign-in, otherwise `403 not_an_admin`. On a demo, see [[#In demo mode]] |
| `/mcp` | An agent key, see [[Connect your agent]]. **No key works in demo mode**, see [[#In demo mode]] |
| `/api/v1/vaults/...` reads (`GET`) | A sign-in with access to the Vault, see [[#Who can open a Vault]]; **none in demo mode**, for the Vaults a visitor reads |
| `/api/v1/vaults/...` writes and Vault control | A sign-in with enough access to the Vault; **refused with `403 demo_read_only` in demo mode**. The route exists there, so the answer is never `404` |
| `/api/v1/vaults/{vault_id}/attachments` (upload) | A sign-in **or** an agent key with read and write on the Vault, while MCP and its writes are on; same demo-mode refusal as other writes |
| `/api/v1/removed-vaults*` | An admin's sign-in, otherwise `403 not_an_admin`; on a demo, see [[#In demo mode]] |
| `/api/v1/folders` (`GET` and `POST`) | An admin's sign-in, otherwise `403 not_an_admin`; **refused with `403 demo_read_only` in demo mode** |
| `/api/v1/whats-new` | A sign-in; **refused with `403 demo_read_only` in demo mode** |
| `/api/v1/demo/analytics` | None. **Exists in demo mode only**; elsewhere it is a plain `404` |
| `/api/v1/vaults/{vault_id}/transfers/{*path}` | No key: the transfer link's own signed query string is the credential, and only while MCP is enabled and the agent key behind the link still reaches the Vault, see [[#Transfer links]] |

### In demo mode

On a public demo (`HATCHDOOR_DEMO_MODE=true`) nobody signs in, and a cookie from before it opens nothing. Every request that would change something answers `403 demo_read_only`, before any proof is asked. `POST .../resolve-batch` reads, so it works. `/mcp` answers `403` with a JSON-RPC error that says the server is a public demo.

**With a demo person** every read answers a visitor as it answers that person. `GET /api/v1/session` is `{"state": "visiting", "person": {...}, "sign_in_days"}`. The routes for people, groups, keys, settings, security and removed Vaults answer too, when that person may read them. They leave out what a demo hides, and an object that misses something for that reason names the fields in `hidden_in_a_demo`:

```json
{ "type": "managed_git", "mode": "pull_only", "hidden_in_a_demo": ["repository_url"] }
```

**A read that fails** with a `5xx` keeps its `code` and `retryable`, and its `message` is a general sentence. The same goes for the `error` of a Vault in `participants`. The real reason, which can name a folder or an address of the server, is not sent. This holds with nobody picked too.

**With nobody picked** the session, sign-in, `/api/v1/me`, people, groups, settings and security routes do not exist: `404`, or `405` for another method than `GET`. Reads of a Vault are public for every Vault that is on.

A sign-in is a cookie, which `POST /api/v1/sign-in`, `POST /api/v1/setup`, `POST /api/v1/invite` and `POST /api/v1/reset` set (see [[#Signing in]]). Its name starts with `hatchdoor_sign_in_` and ends with a few characters of this install's own, so that two installs at one host name do not replace each other's: keep the cookie under the name it came with. Over HTTPS the name starts with `__Host-hatchdoor_sign_in_` and the cookie is `Secure`. That one counts over HTTPS only, and the other over plain HTTP only. It works on every route above that needs a sign-in, reads and changes alike, and there is no other way to send it: no header and no query parameter carries it. An agent key is sent as `Authorization: Bearer <key>`, where the word `Bearer` may be in any case.

Every authentication `401` Hatchdoor sends, the manual's private pages and `/mcp` included, carries `X-Hatchdoor-Auth: required`. A sign-in proxy in front of Hatchdoor can answer `401` too: the web app opens its sign-in page only when the header is there, and otherwise sends the browser to sign in with the proxy. See [[How to troubleshoot common problems#Sign-in may be required]].

Outside demo mode, every route except `/mcp` answers `403` to a request other than `GET`, `HEAD` or `OPTIONS` that comes from another website: a `Sec-Fetch-Site` other than `same-origin` or `none`, or, without that header, an `Origin` that is neither the address the request was sent to nor `HATCHDOOR_PUBLIC_URL`'s. A request with neither header passes this check, so a script needs none of them. See [[The security model#Changes sent from another website]].

Every response, on every route including `/mcp`, carries these headers:

| Header | Value |
| --- | --- |
| `Content-Security-Policy` | `script-src 'self'; connect-src 'self'; object-src 'none'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'`. A demo that counts its visits has the origin of its Umami script after both `'self'`. A response with a policy of its own, such as an SVG asset's `sandbox`, keeps it, with this one after it |
| `X-Frame-Options` | `DENY` |
| `X-Content-Type-Options` | `nosniff` |
| `Referrer-Policy` | `same-origin` |
| `Strict-Transport-Security` | `max-age=31536000`, only over HTTPS and only while `HATCHDOOR_HTTPS_ONLY` is on |

## Health & startup

| Method | Path | Purpose |
| --- | --- | --- |
| GET | `/health` | Liveness probe, also used by the container's own `--healthcheck`. Returns `200 ok` as plain text. |
| GET | `/ready` | `200 ready` once the search model is set up and every active Vault's first index has settled, else `503 not ready`. A Vault that failed to index, or has no folder, counts as settled: its problem shows on that Vault (`GET /api/v1/vaults`), not here. An instance with no active Vaults is ready as soon as the model is set up. The exception is a Vault list that needs recovery (see [[Vault lifecycle states#Registry recovery]]): it stays `503` until the file is fixed. Once `200`, it stays `200` through later reindexing. |
| GET | `/api/startup-status` | JSON legacy startup-progress snapshot (model download/index progress). While first-run indexing runs, `percent` and `eta_seconds` cover every active Vault, including ones still waiting their turn, and `percent` never goes down; the `notes_*`, `chunks_*` and `tokens_*` counters describe only the Vault indexing right now. While `downloading`, `step` is `download` as the model's files arrive (with `downloaded_bytes`, `total_bytes` and `percent`, per file) and `load` once they are on disk; a download that receives no data for 60 seconds, or runs past two hours, turns `failed` with a message saying so. With an external search model set in `.env`, `step` is `connect` while its server is reached, `model` is `the external search model`, and once the server has failed to answer `message` says so. This route needs no sign-in, so it never names the server, the model or why it has not answered: `get_model_setup_status` and the log do. `Cache-Control: no-store`. |

## Signing in

Every body and answer is JSON, and every answer carries `Cache-Control: no-store`. A script signs in the same way a browser does and keeps the cookie, as `curl` does with `-c` and `-b`.

| Method | Path | Purpose |
| --- | --- | --- |
| GET | `/api/v1/session` | Where this caller stands: `{"state": "not_set_up"}`, `"signed_out"`, `"damaged"` (the files that say who can sign in cannot be read), or `{"state": "signed_in", "person": {"id": "…", "sign_in_name": "alex", "admin": true}}`. A person's `id` stays the same when their sign-in name changes. `sign_in_days` is how long a sign-in lasts here at most. `sign_in_service` is the name of the outside sign-in service, only for a caller who is not signed in and only when one is connected. `sign_in_direct` is `true` beside it when the web app goes there without showing its sign-in page, and is left out otherwise. `old_web_token` is `true` beside `not_set_up` after an update from 2.x, while the web token of 2.x opens the setup. `agents_of_2x_until` stands beside it while the MCP password of 2.x works, with the time it stops. The routes below that answer like this one leave all five out. |
| POST | `/api/v1/setup/check` | Whether a setup link still works, without using it up. Body: `{"code"}`, the part of the link after `#`. `204`, or `410 setup_link_dead`. |
| POST | `/api/v1/setup` | Finish the setup: make the first admin and sign them in. Body: `{"code", "sign_in_name", "password", "authenticator_key", "authenticator_code", "keep_signed_in"?}`. Sets the cookie and answers like `/api/v1/session`. Without a key and its code it finishes nothing and answers `401 authenticator_setup_needed`. |
| POST | `/api/v1/setup/old-token` | After an update from 2.x, trade the web token it had for the code of a setup link. Body: `{"token"}`. Answers `{"code"}`, which `/api/v1/setup` takes. `401 wrong_old_token`, or `410 old_token_dead` once somebody finished the setup and on an install that had no web token. |
| POST | `/api/v1/setup/leave` | Finish the setup through the outside sign-in service instead, with no password. Body: `{"code", "sign_in_name", "another_account"?}`. Answers like `/api/v1/sign-in-service/leave`. The link is used up only once the person is signed in: by `/api/v1/sign-in-service/return`, or after `code_needed` by `/api/v1/sign-in-service/code`. |
| POST | `/api/v1/invite/check` | Whom an invite link is for, without using it up. Body: `{"code"}`, the part of the link after `#`. `{"sign_in_name", "invited_by", "code_optional", "sign_in_service"?}`, or `410 invite_link_dead`. `sign_in_service` is the name of the outside sign-in service, when one is connected. `code_optional` is `true` for a person who may do without a code from their phone. |
| POST | `/api/v1/invite` | Join with an invite link, and be signed in. Body: `{"code", "sign_in_name"?, "password", "authenticator_key", "authenticator_code", "keep_signed_in"?}`. Sets the cookie and answers like `/api/v1/session`. Without a key and its code it finishes nothing and answers `401 authenticator_setup_needed`. A person with `code_optional` needs neither and chooses a password of at least 15 characters. With `"with_a_code": true` they set one up like anyone else. Send the `sign_in_name` that the check gave, and a person whom an admin renamed meanwhile is told so instead of joining under a name they never saw. |
| POST | `/api/v1/invite/leave` | Join through the outside sign-in service instead. Body: `{"code", "another_account"?}`. Works like `/api/v1/setup/leave`. |
| POST | `/api/v1/reset/check` | Whom a reset link is for, without using it up. Body: `{"code"}`, the part of the link after `#`. `{"sign_in_name", "authenticator_code_needed", "code_optional"}`, or `410 reset_link_dead`. |
| POST | `/api/v1/reset/prove` | Give the code of the person's authenticator app, when `authenticator_code_needed` is `true`. Body: `{"code", "authenticator_code"}`. `{"proof"}`, which goes with the new password within 15 minutes. |
| POST | `/api/v1/reset` | Choose a new password with a reset link, and be signed in here and nowhere else. Body: `{"code", "sign_in_name"?, "password", "proof"?, "authenticator_key"?, "authenticator_code"?, "keep_signed_in"?}`. Sets the cookie and answers like `/api/v1/session`. A link that needs a code takes the `proof` of the route above. Any other takes a key and its code, and without them finishes nothing and answers `401 authenticator_setup_needed`. `sign_in_name`, `code_optional` and `with_a_code` work as for an invite. |
| POST | `/api/v1/sign-in` | Sign in. Body: `{"sign_in_name", "password", "authenticator_code"?, "authenticator_key"?, "keep_signed_in"?}`. A person who has a code sends it. One who has none yet sends a key and its code. One who may do without a code, and whose password has at least 15 characters, sends neither. Sets the cookie and answers like `/api/v1/session`. |
| POST | `/api/v1/sign-in-service/leave` | Begin a sign-in through the [[How to connect a sign-in service\|outside sign-in service]]. Body: `{"keep_signed_in"?, "another_account"?}`. `{"address"}`, where to send the browser. Sets a cookie that lasts ten minutes and has to come back with the next route. |
| POST | `/api/v1/sign-in-service/return` | End the trip, with what the service put behind `/auth/callback`. Body: `{"code"?, "state"?, "error"?, "error_description"?}`. The answers are below. |
| POST | `/api/v1/sign-in-service/code` | Give the code from the phone after `code_needed`. Body: `{"authenticator_code", "authenticator_key"?, "keep_signed_in"?}`. Sets the cookie and answers like `/api/v1/session`. |
| POST | `/api/v1/sign-out` | End this sign-in, on the server too. `204`, also for a caller who was not signed in. |

`POST /api/v1/sign-in-service/return` answers with one of five:

- `{"state": "signed_in", "person"}`, with the cookie of a sign-in.
- `{"state": "code_needed", "service", "sign_in_name", "words", "authenticator"?}`: the service used no strong word, so the person gives a code to the next route, within ten minutes. `words` are the ones it used. `authenticator` is there for a person who has no code yet, as in `authenticator_setup_needed` below.
- `{"state": "stranger", "service", "account"?}`: the account belongs to nobody here. Nothing was made.
- `{"state": "tied", "service"}`: the trip began at `/api/v1/me/sign-in-service/leave`, and the account is the person's own now.
- `{"state": "proved", "service"}`: the trip began at `/api/v1/me/proof/leave`, and counts as proof for 15 minutes.

`POST /auth/signed-out` is for the service, and not for a browser: the address it sends its sign-out message to (OpenID Connect Back-Channel Logout 1.0). The body is a form with `logout_token`. A message that the service signed for this Hatchdoor ends the sign-in it names, or every sign-in the person made through the service when it names only the person. `200`, also when nothing was left to end, `400` with `{"error": "invalid_request"}` for a message that does not hold, or `503` with `{"error": "temporarily_unavailable"}` when Hatchdoor cannot check one or save what it ended, for example because the service does not answer it or the disk is full. A service such as Pocket ID sends a message again after `503` and never after `400`.

After a trip that began on a setup or invite link, `signed_in` is the new person, `account_taken`, `setup_link_dead` and `invite_link_dead` below can come back, from this route and from `/api/v1/sign-in-service/code`, and a sign-in is never kept, whatever `keep_signed_in` says.

`authenticator_code` is the six digits an authenticator app shows: a time-based code (TOTP, RFC 6238) with SHA-1, six digits and steps of 30 seconds. Hatchdoor takes the code of the current step and of the one before and after it, and each code once. `authenticator_key` is the key that app holds, 32 letters and digits in base32 (`A` to `Z` and `2` to `7`). A script can make one itself, or use the one a refusal brings. It is kept once a code made with it was right, and only for a person who has none.

`keep_signed_in` is `false` unless sent. A sign-in lasts `sign_in_days` at most, 30 unless an admin chose fewer; one that is not kept also ends after a day without use. Opening the event stream, or a request with the header `X-Hatchdoor-Unattended`, which the web app sends from a page nobody has touched for ten minutes, does not count as use.

A request can say whose it is meant to be with the header `X-Hatchdoor-Person` and that person's `id`, as the web app does. When the sign-in it carries belongs to somebody else, the answer is the same `401` as without a sign-in, and nothing is changed. The routes that need no sign-in ignore the header.

The routes that sign in set a second cookie beside the sign-in, `hatchdoor_device_` and the same characters, with `__Host-` in front over HTTPS. It opens nothing. Send it back at the next sign-in, and the person is not told that a new device signed in as them.

A refusal is `{"code", "error", "field"?}`, with a sentence for people in `error`. `authenticator_setup_needed` also brings `authenticator`: `{"key", "address", "scan"}`, a new key, the `otpauth://` address that hands it to an app, and the square code to scan as rows of `0` and `1`. Hatchdoor keeps nothing of it until the key comes back with a code.

| Status | `code` | When |
| --- | --- | --- |
| `401` | `wrong_name_or_password` | The name and the password don't go together. One answer for an unknown name, a wrong password and a removed person. |
| `401` | `authenticator_code_needed` | The password was right, and the code is missing. |
| `401` | `authenticator_setup_needed` | The name and the password will do, and the person has no code yet and needs one: send `authenticator_key` and `authenticator_code` with them. |
| `401` | `wrong_authenticator_code` | The code was wrong, is no longer valid or was used before. `error` says which. |
| `429` | `too_many_tries` | Too many wrong guesses from this address or at this name. `Retry-After` has the seconds to wait, 30 at most. Every route that takes a password, a code, an agent key or the code of a link can answer this, `/api/v1/me*` and `/mcp` included. See [[The security model#Wrong guesses]]. |
| `409` | `not_set_up` | Nobody has set this Hatchdoor up, so nobody can sign in. |
| `410` | `setup_link_dead` | The setup link was used, is older than 24 hours, was replaced by a newer one, or somebody has finished the setup. |
| `401` | `wrong_old_token` | That is not the web token this Hatchdoor had on 2.x. |
| `410` | `old_token_dead` | The web token of 2.x opens nothing: somebody has finished the setup, or this install had none. |
| `409` | `sign_in_name_changed` | An admin gave the person another name since they opened their invite link or reset link. `error` says which, and the link still works. |
| `410` | `invite_link_dead` | The invite link was used, is older than 7 days, was replaced by a newer one, or an admin removed the person. One answer for all of them. |
| `403` | `reset_proof_needed` | The reset link takes no password without a `proof` from `/api/v1/reset/prove`, and none was sent, it is older than 15 minutes, or the person's codes come from another app since. |
| `410` | `reset_link_dead` | The reset link was used, is older than 24 hours, or was replaced or cancelled. One answer for all of them. |
| `422` | `unusable` | The chosen name, password or key will not do. `field` is `sign_in_name`, `password` or `authenticator_key`, and `error` says why. A password has at least 8 characters, or 15 for a person without a code, and is not one of the most common ones. |
| `409` | `no_sign_in_service` | No outside sign-in service is connected. |
| `410` | `sign_in_trip_ended` | The trip to the service took longer than ten minutes, began in another browser or with another sign-in, or ended already. |
| `403` | `sign_in_service_refuses_address` | The service does not send people back to the address this caller uses. |
| `403` | `sign_in_service_refused` | The service did not sign the person in, because they turned back for instance. |
| `503` | `sign_in_service_down` | The service did not answer. |
| `503` | `sign_in_service_answer` | The service answered with something that cannot be checked or trusted. The log says what. |
| `503` | `people_files_damaged` | The files that say who can sign in cannot be read. The log says which. |
| `400`, `413`, `415`, `422` | `invalid_request` | The body is not the JSON this route reads, or is larger than 16 KiB. |
| `500` | `internal_error` | The state folder did not take the change, so nothing happened. The log says why. |

To set up a fresh install without a browser, read the link from `setup-link.txt` in the state folder, or have `hatchdoor --setup-link` print a fresh one, and send its code to `/api/v1/setup`. [[How to deploy Hatchdoor with an agent]] shows the commands. `hatchdoor --reset-link <sign-in name>` prints a reset link for one person in the same way, on a line of its own. [[How to get back in when you are locked out#There is no admin to ask]] says what it does.

### Your own sign-in

What the page **Your sign-in and agent keys** in Settings uses. Every route here works on the person whose sign-in the request carries, and on nobody else. A change answers `204`.

| Method | Path | Purpose |
| --- | --- | --- |
| GET | `/api/v1/me` | How this person signs in, where they are signed in, and what they have not been told yet. The fields are below. |
| POST | `/api/v1/me/proof` | Give proof on its own. Body: `{"proof"}`. |
| POST | `/api/v1/me/proof/leave` | Give proof with a fresh sign-in at the outside sign-in service, for a person who has an account there and no authenticator app. No body. Answers like `/api/v1/me/sign-in-service/leave`. |
| POST | `/api/v1/me/password` | Choose a password, for a person who has none. Body: `{"new_password", "proof"?}`. At least 8 characters for a person who has a code or has to have one, else 15. Signs nobody out. |
| POST | `/api/v1/me/password/remove` | Remove the password, and end the other sign-ins made with it. Body: `{"proof"?}`. |
| PUT | `/api/v1/me/password` | Change the password. Body: `{"current_password", "new_password", "sign_out_others"?, "proof"?}`. |
| POST | `/api/v1/me/authenticator/new-key` | A new key for an authenticator app, as `{"key", "address", "scan"}`. Hatchdoor keeps nothing of it, and the old key goes on working. |
| PUT | `/api/v1/me/authenticator` | Use a new key from now on. Body: `{"authenticator_key", "authenticator_code", "sign_out_others"?, "proof"?}`, the code made with the new key. |
| POST | `/api/v1/me/authenticator/remove` | Stop using a code, for a person whom the rule lets off. Body: `{"new_password", "sign_out_others"?, "proof"?}`, a password of at least 15 characters. |
| POST | `/api/v1/me/sign-in-service/leave` | Begin to connect the person's account at the outside sign-in service. Body: `{"proof"?, "another_account"?}`. `200` with `{"address"}`, where to send the browser, and a cookie. `POST /api/v1/sign-in-service/return` ends the trip within ten minutes, with this same sign-in and without another proof. |
| POST | `/api/v1/me/sign-in-service/remove` | Take that account off again, and end the other sign-ins made through it. Body: `{"proof"?}`. |
| POST | `/api/v1/me/sign-ins/end` | End one of the person's other sign-ins. Body: `{"id", "proof"?}`. `POST /api/v1/sign-out` ends the one the request carries. |
| POST | `/api/v1/me/sign-ins/end-others` | End every sign-in but the one the request carries. Body: `{"proof"?}`. |
| POST | `/api/v1/me/notices/settle` | Mark notices as read. Body: `{"ids", "mine"?}`. Needs no proof. `mine: true` says that the person did it themselves. The first device, and each one whose `new_device` notice such a device settled as `mine`, answers for all devices. Any other answers for itself only, unless none of those signed in during the last 30 days, or the fewer days a sign-in lasts here. |

`proof` is the six digits the person's authenticator app shows, or the password of a person without a code. A person with neither has only `/api/v1/me/proof/leave`. A change without it is refused with `403 proof_needed`, unless this sign-in gave proof in the last 15 minutes. A right code counts for those 15 minutes also when the change is then refused for another reason. `sign_out_others` is `true` unless sent.

`GET /api/v1/me` answers with:

- `sign_in_name`, `admin`, and `other_admins`, the sign-in names of the other admins.
- `password`: `{"changed_at"}`, or `null` for a person who signs in through the service alone, and `authenticator`: `{"added_at"}`, or `null` for a person without a code. The time inside is `null` when it is not known.
- `code_needed`: whether this person has to have a code.
- `tie`: the person's account at an outside sign-in service, or `null`. `{"service", "account"?, "waiting"}`: the name of the service, the account's name there unless the service hides it, and `true` when that service is not the one connected now, so that the account opens nothing.
- `sign_in_service`: the name of the service that is connected, or `null`.
- `proved_until`: until when no change asks for proof, or `null`.
- `sign_ins`, the one the request carries first: `id`, `this_device`, `device` ("Firefox on Linux", or `null`), `address`, `place` (`home` for a private address, `outside` for any other, or `proxy` for a private address of a request that came through a proxy), `way_in` (`password` or `service`), `signed_in_at`, `last_used_at`, `kept` and `ends_at`.
- `agent_keys`, the person's own, and `agents`: `{"connect", "change_notes"}`, whether the two agent switches are on. See [[#Agent keys]].
- `home_folders`: `{"ready"}`, whether this server has a place for home folders, so whether a Vault can be added by name. While it has none, an admin also gets what to do about it: `to_add`, `{"volume", "variable"?}`, the line to add under `volumes` in the setup file and, only when that is not enough, one for `environment`, or `in_the_way`, the Vaults that are where the home folders go, each with `vault_id` and `name`.
- `notices`: `id`, `what` (`new_device`, `password_changed`, `password_added`, `password_removed`, `authenticator_added`, `authenticator_replaced`, `authenticator_removed` by an admin, `code_given_up` when the person stopped using theirs, `password_reset` with an admin's link, `password_reset_from_server` with a link of the command, `tie_made` and `tie_removed` for an account at the outside sign-in service, `key_made`, `key_changed` and `key_cancelled` for an agent key, `key_from_2x` for the first admin after an update from 2.x whose agents still share one token, or `public_demo` for every admin after the server was a public demo), `at`, `by` (the sign-in name of the admin who did it, else `null`), `by_agent` (the name of the agent key that did it, only for an agent of the person's own, and `by` is then that person), `service` (the name of the service, for the two about an account there), `key` (the agent key the last four are about: `id`, `name`, `level` and `vaults`, and `ends_at` for `key_from_2x`), `device_id` (the same for two notices about one device), `device`, `address` and `place`. `public_demo` has `public_demo` too, in the form of `look_at` under [[#Security]], and settling it once answers for all devices.

Beside `unusable`, `invalid_request` and `internal_error` above, these refuse:

| Status | `code` | When |
| --- | --- | --- |
| `401` | `sign_in_ended` | The sign-in ended while the request was on its way. |
| `403` | `proof_needed` | The change needs `proof`, and none was sent. |
| `403` | `wrong_proof` | The code or the password in `proof` was wrong, or the code is no longer valid or was used before. |
| `403` | `code_needed_here` | This person has to have a code, so they cannot stop using it, or has none to stop using. |
| `403` | `wrong_current_password` | `current_password` is not the person's password. |
| `404` | `sign_in_not_found` | No other sign-in of this person has that `id`, or it ended already. |
| `422` | `wrong_authenticator_code` | The code does not go with the new `authenticator_key`. |
| `409` | `account_taken` | The account at the service belongs to somebody else here. |
| `409` | `tied_already` | The person connected an account at this service before. |
| `404` | `no_tie` | The person has no account at a service on file. |
| `409` | `last_way_in` | The account or the password is the person's only way in. An account that waits is no way in. |
| `404` | `no_password` | The person has no password to change or remove, or to replace by a longer one when they stop using a code. |
| `409` | `has_a_password` | The person has a password already, so `PUT` changes it. |
| `403` | `no_proof_possible` | The person has no password and no authenticator app, and their service is no longer connected, so nothing can show that it is them. |

These come from `/api/v1/sign-in-service/return` after a trip for a proof:

| Status | `code` | When |
| --- | --- | --- |
| `403` | `another_account` | The person signed in with another account than their own. |
| `403` | `sign_in_not_fresh` | The service did not have them sign in again, or did not say when they did. |
| `403` | `proof_too_weak` | The person has to have a code, and the service used no strong word. |

### People

What the page **People and groups** in Settings uses. Everyone who is signed in reads the list. A change needs an admin's sign-in, and gets `403 not_an_admin` from anyone else.

| Method | Path | Purpose |
| --- | --- | --- |
| GET | `/api/v1/people` | Who is on this server, as `{"people": [...], "groups": [...]}`, in the order they were added. The fields are below. |
| POST | `/api/v1/people` | Add a person. Body: `{"sign_in_name", "group_ids"?}`, the groups to put them in. Their home folder is made too, where the server has a people folder. `201` with `{"id", "sign_in_name", "code", "link", "ends_at"}`: the invite link, which no later answer shows again. |
| POST | `/api/v1/people/{person_id}/invite` | Make a new invite link for someone who has not joined yet, and end the one before it. `{"code", "link", "ends_at"}`. |
| PUT | `/api/v1/people/{person_id}/sign-in-name` | Rename a person. Body: `{"sign_in_name"}`. `204`. |
| PUT | `/api/v1/people/{person_id}/admin` | Make a person an admin, or take the role away. Body: `{"admin", "proof"?}`. `204`. |
| POST | `/api/v1/people/{person_id}/reset-link` | Make a reset link for somebody else, and end the one before it. Body: `{"proof"?}`. `{"code", "link", "ends_at"}`. |
| POST | `/api/v1/people/{person_id}/reset-link/cancel` | End the reset link that waits for this person, if there is one. `204`. |
| POST | `/api/v1/people/{person_id}/authenticator/remove` | Remove the authenticator app of somebody else and end all their sign-ins. Body: `{"proof"?}`. `204`, also when they had none. |
| POST | `/api/v1/people/{person_id}/sign-in-service/remove` | Take off the account of somebody else at the outside sign-in service, and end the sign-ins they made through it. Body: `{"proof"?}`. `204`, also when they had none. |
| POST | `/api/v1/people/{person_id}/sign-ins/end` | End every sign-in of somebody else. Body: `{"proof"?}`. `204`. No route says which devices somebody else is signed in on. |
| POST | `/api/v1/people/{person_id}/remove` | Remove a person, end their sign-ins and take them out of every group. Body: `{"proof"?}`, which only the removal of an admin needs. `204`. |
| POST | `/api/v1/groups` | Add a group. Body: `{"name", "person_ids"?}`. `201` with `{"id", "name"}`. |
| PUT | `/api/v1/groups/{group_id}/name` | Rename a group. Body: `{"name"}`. `204`. |
| DELETE | `/api/v1/groups/{group_id}` | Remove a group, and with it everything shared with it. `204`. |
| PUT | `/api/v1/groups/{group_id}/people/{person_id}` | Put a person in a group. `204`, also when they are in it already. |
| DELETE | `/api/v1/groups/{group_id}/people/{person_id}` | Take a person out of a group. `204`, also when they are not in it. |

`link` starts with the public address, and is `null` when none is set. The link is then `/invite#` or `/reset#` and the `code`, after whatever address people open this server at. `proof` works as it does [[#Your own sign-in|for your own sign-in]].

Each person in the list has:

- `id`, which stays the same when the name changes, `sign_in_name`, `admin`, and `you`, `true` for the person who asks.
- `invite`, only for someone who has not joined yet: `{"ends_at", "ran_out"}`.
- `reset_link`, only when an admin asks and only while one waits: `{"ends_at", "made_on_server"}`, `true` when the command on the server made it.
- `agent_keys`, only when an admin asks. See [[#Agent keys]].
- `signs_in_with`, only when an admin asks: `password` and `authenticator`, as far as the person has them.
- `tie`, only when an admin asks: the person's account at an outside sign-in service, as in `GET /api/v1/me`.
- `code_optional`, only when an admin asks and only when `true`: the person may do without a code.
- `demo_person`, only when an admin asks and only on the person whom visitors of a public demo look around as: `here` when an admin picked them, `on_server` when `HATCHDOOR_DEMO_PERSON` names them.

Each group has `id`, which stays the same when the name changes, `name`, and `people`, the `id` of each person in it. Everyone who is signed in sees them all.

These refusals come on top of the ones above:

| Status | `code` | When |
| --- | --- | --- |
| `403` | `not_an_admin` | Only an admin can make this change. |
| `403` | `not_yourself` | An admin makes no reset link for themselves and removes neither their own authenticator app nor their own account at the sign-in service this way. |
| `404` | `person_not_found` | Nobody on this server has that `id`. |
| `409` | `last_admin` | The change would leave the server without an admin, or without one who can sign in. |
| `409` | `not_joined` | Someone who has not joined yet cannot be an admin, and gets a new invite link instead of a reset link. |
| `409` | `already_joined` | The person has joined, so they get no invite link. |
| `409` | `sign_in_name_taken` | Somebody on this server has that name, in these or other capitals. |
| `409` | `sign_in_name_used` | Somebody else had that name before, so it is not given out again. |
| `404` | `group_not_found` | No group on this server has that `id`. |
| `409` | `group_name_taken` | Another group has that name, in these or other capitals. |
| `422` | `unusable` | A group's name is empty, longer than 60 characters or holds an invisible character. `field` is `name`. |

### Security

What the page **Security** in Settings uses. Every route needs an admin's sign-in, and gets `403 not_an_admin` from anyone else. The settings themselves are saved with `PATCH /api/settings`, which takes a `proof` for `HATCHDOOR_SECOND_STEP`, `HATCHDOOR_TRUSTED_PROXY` and `HATCHDOOR_HTTPS_ONLY` and answers `403 proof_needed` without one. An agent key opens none of these.

| Method | Path | Purpose |
| --- | --- | --- |
| GET | `/api/v1/security` | Everything the page shows. The fields are below. |
| GET | `/api/v1/security/news` | `{"news"}`, whether something happened that this admin has not seen on the page, or `look_at` below is there for them. |
| POST | `/api/v1/security/seen` | This admin saw the page. Body: `{"as_of"}`, the time in the answer they saw, so that something that happened since stays new. `204`. |
| POST | `/api/v1/security/sign-in-service` | Connect an outside sign-in service. Body: `{"name"?, "address", "client_id", "client_secret", "strong_words"?, "proof"?}`. Without a `name` it is called after the host in the address, and without `strong_words` it begins with the shipped ones. Hatchdoor asks the service who it is before it answers. `204`. |
| PUT | `/api/v1/security/sign-in-service` | Change it. The body is the same, with an optional `sign_out` and `current_address`, the address you saw: another one is refused. An empty `client_secret` keeps the one there is, at the same address. Another `address` is another service: everyone connects their account again, and the sign-ins made through the old one end, except the one that asks, unless `sign_out` is `false`. `204`. |
| POST | `/api/v1/security/sign-in-service/disconnect` | Go without one. Body: `{"current_address"?, "sign_out"?, "proof"?}`, with the first two as above. The accounts people connected are kept, and work again when a service at the same address is connected. `204`. |
| POST | `/api/v1/security/sign-in-service/direct` | Go straight to the service, or show the sign-in page again. Body: `{"direct", "proof"?}`. `204`, or `409 no_sign_in_service` when none is connected. |
| POST | `/api/v1/security/sign-everyone-out` | End every sign-in on this server but the one the request carries. Body: `{"proof"?}`. `204`. |
| GET | `/api/v1/security/demo` | Whom visitors of a public demo look around as, and what they would see. The fields are below. |
| POST | `/api/v1/security/demo/seen` | This admin saw when the server was a public demo, so `look_at` below goes away for them. `204`. |
| PUT | `/api/v1/security/demo` | Pick the demo person. Body: `{"person_id", "proof"?}`, where `null` picks nobody. `204`, or `409 demo_person_set_on_server` while `HATCHDOOR_DEMO_PERSON` names one. |

`GET /api/v1/security` answers with:

- `as_of`, when this was true.
- `events`, the newest first: `at`, `what` (`guessing`, `admin_made`, `admin_key_made`, `second_step_lifted`, `way_in_reset`, `code_removed`, `account_removed`, `service_connected`, `service_changed` or `service_disconnected`), `is_new`, and as far as they apply `by` and `person` (sign-in names), `key` (the name of an agent key), `service` (the name of a sign-in service) and `tries`. `guessing` never has `by`. In any other, no `by` means that the server's command or its environment did it.
- `wrong_tries`, of the last 30 days: `passwords`, `codes`, `agent_keys`, `links`, `made_to_wait`, `plain_http`, `names` (each with `person_id`, `sign_in_name`, `has_code`, `tries`, and `lately` for those since yesterday), and `nobody` with `nobody_lately` for the names that nobody here has.
- `guessing_from`: from how many tries at one person since yesterday it counts as guessing.
- `without_a_code`: the sign-in names of the people who have a password and no code, and are no admin.
- `agent_keys`: how many keys work now.
- `token_from_2x`: `{"ends_at", "yours"}`, only while the shared token from 2.x works. `yours` says whether the key belongs to the admin who asks.
- `home_folders`: `{"ready"}`, and what is missing when it is `false`, as in `GET /api/v1/me`.
- `service`: the outside sign-in service, or `null`: `name`, `address`, `client_id`, `strong_words`, `direct` (whether the web app goes straight there), `set_on_server` (`true` when the environment names it), `people`, how many connected their account, and `only_way_in`, the sign-in names of those among them who have no password. Never the secret.
- `an_admin_has_a_password`: `false` when only the service lets the admins in.
- `shipped_strong_words`: the words for a strong sign-in that a new service begins with.
- `public_url`, only when one is set: the public address.
- `arrival`, how this very request arrived: `address`, `at_home`, `https`, `proxy` (the address of a program that passed it on), `proxy_is_named`, and `claimed_address`, the visitor's address according to a proxy that nobody named.
- `settings`: the four settings of the page and the two agent switches, as `GET /api/settings` has them.
- `public_demo`: `on`, whether the server is a demo now, and `person`, the sign-in name of the demo person or `null`. After the switch went off it also has `look_at`, the last time the server was a demo, until this admin sent `POST /api/v1/security/demo/seen`. That is `from`, `to`, `person` (whom visitors looked around as, or `null`) and `vaults` (with nobody picked, how many Vaults anyone could read, else `null`).

`GET /api/v1/security/demo` answers with:

- `demo`, whether the server is a demo now.
- `person_id`, the demo person or `null`, and `named_on_server`, the name in `HATCHDOOR_DEMO_PERSON` or `null`. `nobody_has_that_name` is `true` when somebody is named or picked who is not here, so a demo would not start.
- `agents_can_connect` and `two_way_vaults` (each with `vault_id` and `name`), the other two things that keep a demo from starting. The first does so only while nobody is picked.
- `people`, everyone who can be picked: `id`, `sign_in_name`, `admin`, `joined`, `reads` (the IDs of the Vaults they read), `agent_keys` and `devices` as numbers, and the name of one of each in `an_agent_key` and `a_device`.
- `vaults`: `vault_id`, `name`, `enabled`, `notes` and `demoted_notes`, which are `null` when the folder cannot be read.
- `groups`, their names, and `service`, the name of the outside sign-in service or `null`.
- `last_time`, the last time the server was a demo, in the form of `look_at` above. Left out when it never was one, and on a demo.

These refuse the routes that connect, change and disconnect a service and go straight to it, beside `unusable` with a `field` and those above:

| Status | `code` | When |
| --- | --- | --- |
| `422` | `no_sign_in_service_there` | Nothing answered at the `address`, or it is no sign-in service. `error` says which. |
| `422` | `sign_in_service_elsewhere` | The service uses another address for itself, which `error` names. |
| `409` | `sign_in_service_there` | One is connected already. |
| `409` | `no_sign_in_service` | None is connected, so there is nothing to change. |
| `409` | `set_on_the_server` | The environment names the service. |
| `409` | `service_changed_meanwhile` | Another admin changed the service while this change was on its way, or it is not at `current_address`. Read `service` again first. |
| `409` | `service_is_only_way_in` | The admin who asks has no other way in, and would lose it with the old service. |

### Agent keys

What **Agent keys** in Settings uses. A sign-in opens these routes and an agent key never does. An agent with an admin key makes, changes and cancels the ordinary keys of its own admin and of people who are not admins with the [[MCP tools reference#People, groups, keys and settings|MCP tools]].

| Method | Path | Purpose |
| --- | --- | --- |
| POST | `/api/v1/me/agent-keys` | Make a key for yourself. Body: `{"name", "level", "vaults", "ends_at"?, "proof"?}`. `201` with `{"id", "key", "address"}`. `key` is the secret, which no later answer shows again. `address` is where an agent takes it, or `null` when no public address is set: then it is `/mcp` at the address you use. |
| PATCH | `/api/v1/me/agent-keys/{key_id}` | Change a key of yours. Body: any of `{"name", "level", "vaults", "ends_at", "proof"}`; what is left out stays. The secret stays the same. A higher level and more Vaults need `proof`, the rest does not. `204`. |
| DELETE | `/api/v1/me/agent-keys/{key_id}` | Cancel a key of yours, or take an ended one off the list. Needs no proof. `204`. |
| POST | `/api/v1/people/{person_id}/agent-keys` | Make a key for somebody, as an admin. Body and answer as above. The key works as that person. |
| DELETE | `/api/v1/people/{person_id}/agent-keys/{key_id}` | Cancel somebody's key, as an admin. `204`. |

`level` is `read`, `read_write`, `manage` or `admin`. An admin makes an `admin` key for themselves only, with `vaults` `"every"` and an `ends_at` a year away at most, and it is cancelled when they stop being an admin. `vaults` is `"every"`, which includes Vaults shared with the person later, or `{"picked": ["<vault_id>", ...]}`. `ends_at` is a time such as `2027-03-31T22:00:00Z`, or `null` for a key that goes on until it is cancelled.

A key in a list has `id`, `person_id`, `name`, `level`, `vaults`, `made_at`, `made_by` (the sign-in name of the admin who made it, or `null` when its person or an agent of theirs did), `ends_at`, `ended` and `last_used_at`, which is saved at most once a minute. [[The security model#The shared token from 2.x|The shared token from 2.x]] also has `from_2x`: `true`, and nobody's before the setup is finished, so no list shows it until then.

| Status | `code` | When |
| --- | --- | --- |
| `404` | `agent_key_not_found` | The person has no key with that `id`, or it was cancelled. |
| `403` | `not_an_admin` | Somebody who is not an admin asked for an `admin` key. |
| `409` | `agent_key_ended` | The key is past its end date, so it cannot be changed. The two attachment routes answer `401` with this code to the shared token from 2.x after its last day. |
| `404` | `vault_not_found` | A picked Vault does not exist, or the person cannot reach it. |
| `422` | `unusable` | The name is empty or longer than 100 characters, no Vault was picked, or the end date is past. For an `admin` key also: no end date or one more than a year away, picked Vaults, or a person who is not you. `field` is `name`, `level`, `vaults` or `ends_at`. The shared token from 2.x refuses a later end or none, a higher level, more Vaults and another name this way. |

## Manual

The manual built into the running version, as plain Markdown. These routes never read a Vault or the settings. Wikilinks in a page become relative links to other `/docs/<page>.md` addresses. A page's name is its path in the manual, each folder's number dropped and every part lowercased with dashes, so this page is `reference/http-api-reference`.

| Method | Path | Purpose |
| --- | --- | --- |
| GET | `/docs/<page>.md` | One page, `text/markdown; charset=utf-8`. An unknown page is a plain-text `404`. |
| GET | `/docs/index.md` | The Home page, then a list of every page. |
| GET | `/docs/deploy.md` | [[How to deploy Hatchdoor with an agent]], at a short address to hand an agent. |
| GET | `/docs/search?q=<words>` | JSON `{ "results": [{ "name", "title", "excerpt" }] }`, at most 5 pages, best first. The same word search as the MCP `search_docs` tool. Only the first 200 characters of `q` count. |
| GET | `/llms.txt` | A plain-text list of every page in the [llms.txt](https://llmstxt.org) format, the deploy page first. |

A page marked `private: true` in its frontmatter answers `/docs/<page>.md` only for somebody who is signed in, `401` otherwise, and appears in the index and search only for them. It never appears in `/llms.txt`. The MCP docs tools serve private pages too.

## Browser app

| Method | Path | Purpose |
| --- | --- | --- |
| GET | `/`, `/stats`, `/graph`, `/settings`, `/v/{vault_id}/n/{slug}` | The browser app, `200`. |
| GET | any other path, outside `/api/`, `/vault-assets/`, `/docs/`, `/llms.txt`, `/cdn-cgi/` and paths starting `/health` | The browser app with a `404` status, when no built file matches. The app shows a not-found page with a way back to your notes. |

Paths under `/api/`, `/vault-assets/`, `/docs/` and `/cdn-cgi/`, plus `/llms.txt` and any path starting `/health`, never get the app. An unknown one there is a plain `404`, so a script calling a mistyped API path gets an error, not a page of HTML. The service worker lets `/cdn-cgi/` navigations reach the network so Cloudflare can handle its own endpoints, including the Access sign-in return. It does the same for an address carrying the `hatchdoor-sign-in` query parameter, which the app adds when a sign-in proxy refused the API, so the proxy sees that page load and can sign the browser in. The page loads that follow it reach the network too, so the proxy's login pages work when they are on Hatchdoor's own address. That ends when the app has loaded again in the tab that left to sign in, or after five minutes. The app removes the parameter once the page has loaded. Every other page load is answered from the installed app's saved copy.

The page is sent before any sign-in is checked. Outside demo mode it is the same file for every address, so it names no note and no Vault.

### Link previews in demo mode

In demo mode (`HATCHDOOR_DEMO_MODE=true`) the page carries a link preview, the title, description and picture a chat app or search engine shows for a shared address. The tags are written into the page's `<head>` when it is sent; the status code does not change.

| Address | `<title>` | `og:title` | Description | `og:type` |
| --- | --- | --- | --- | --- |
| `/v/{vault_id}/n/{slug}`, when the demo serves that note | `<note title> · Hatchdoor` | The note title | The note's `description` property when it is a non-empty string, otherwise its first paragraph of prose. Either is reduced to plain text, with Markdown, wikilink and HTML syntax removed. At most 200 characters, cut on a word with `…`. A note with neither gets the general description | `article` |
| `/`, `/graph`, `/stats`, `/settings` | `Hatchdoor`, `Graph · Hatchdoor`, `Stats · Hatchdoor`, `Settings · Hatchdoor` | `Hatchdoor` | `Self-host your Obsidian vaults: a web UI for you, MCP for your AI agents. No Obsidian, no plugins required.` | `website` |
| Any other address the app answers, and a note address the demo does not serve | `Hatchdoor` | `Hatchdoor` | The same general description | `website` |

Every response carries `<title>`, `<meta name="description">`, `og:title`, `og:description`, `og:type`, `og:site_name` (`Hatchdoor`) and `twitter:card`. When **Public address** (`HATCHDOOR_PUBLIC_URL`) is set it also carries `og:url` (the public address plus the path asked for), `og:image` (the public address plus `/link-preview.png`, one fixed 1200 by 630 picture), `og:image:width`, `og:image:height` and `og:image:alt`, and `twitter:card` is `summary_large_image`. With no public address those are left out and `twitter:card` is `summary`. Hatchdoor never builds an address from the `Host` header or a forwarded header here.

A note address previews the note only when the unauthenticated read of that note would succeed. A missing note, an unknown or disabled Vault, a Vault the demo person cannot open, or a note on a demoted layer when nobody is picked gets the general wording, so a preview tells a fetcher nothing the demo's API would not. Every value is HTML-escaped. `/link-preview.png` is served without a sign-in on every instance.

## Model setup

First-run embedding model selection. Not present in demo mode.

| Method | Path | Purpose |
| --- | --- | --- |
| POST | `/api/model/accept-gemma` | Accept Gemma terms and start downloading/indexing with it. `202` on success, `409` if a model is already active. |
| POST | `/api/model/decline-gemma` | Decline Gemma and use Nomic Embed Text v1.5 instead. Same status codes. |
| POST | `/api/model/retry` | Retry startup with the already-selected model, continuing any files a stopped download already fetched. `409` if terms are still pending or setup is already running, `500` on an internal persist failure. Errors carry `{"error": "<sentence>"}`. |

## Settings

Server-wide instance configuration. On a demo with a demo person the read works and every change is refused. With nobody picked the routes do not exist.

| Method | Path | Purpose |
| --- | --- | --- |
| GET | `/api/settings` | Every known setting: `key`, current `value` (secrets redacted), `configured`, `source`, `locked`, `class` (`instant`/`reindex`), `kind` (text/switch/secret/number/mode/choice). A switch's `value` is always `"true"` or `"false"`, the value Hatchdoor acts on, even when `.env` spells it `1`, `yes` or `on`. A choice's `value` is always one of its options in lower case, and the first option when `.env` names none of them; a save of anything else is refused. Beside the list, read-only `last_agent`: the last MCP client that called a tool, as `{"name": "Claude Code", "connected_at": "2026-10-03T09:00:00Z"}`, or `null` when no agent has connected yet. Also read-only `update_check`: `{"enabled": true, "checked_at": "2026-10-03T09:00:00Z", "update_available": {"version": "2.9.0", "release_url": "https://github.com/BatterWorks/Hatchdoor/releases/tag/v2.9.0"}}`, where `checked_at` is the last daily check (`null` before the first) and `update_available` is `null` unless the check is on and its last answer is newer than the running version (see [[How to upgrade Hatchdoor#Hear about new releases]]). Also read-only `usage_report`: `{"enabled": false, "install_id": null, "report": "{ ... }", "last_sent_at": null}`, where `report` is the exact usage report the next send would carry, as indented JSON text, `install_id` is `null` while the report is off, and `last_sent_at` is the time the last report got through, such as `"2026-10-07T09:00:00Z"`, or `null` while the report is off or before the first one (see [[Usage report reference]]). Also read-only `external_search_model`, only when one is set in `.env`: `{"model": "nomic-embed-text", "address": "http://localhost:11434/v1", "note": "Every note and every search query is sent to this address. Hatchdoor has not tested this model's search quality."}`, never the key (see [[Settings and environment variables reference#External search model (environment-only)]]). |
| PATCH | `/api/settings` | Update one or more settings. Body: `{"updates": {"KEY": "value", ...}, "confirm": ["reindex", ...], "proof"?}`. A change of `HATCHDOOR_MCP_ENABLED`, `HATCHDOOR_MCP_WRITE_ENABLED`, `HATCHDOOR_SECOND_STEP`, `HATCHDOOR_TRUSTED_PROXY` or `HATCHDOOR_HTTPS_ONLY` needs `proof`, as [[#Your own sign-in\|a change of your own sign-in]] does, and answers `403 proof_needed` or `wrong_proof` without a right one. A save that names the proxy your request came through over HTTPS brings a new sign-in cookie, and the one before stops working. |

**`PATCH /api/settings` consequences.** A save that would reindex returns `409` with the machine-readable consequence `reindex` instead of applying. Resend the same request with that value added to `confirm` to proceed. `reindex` is the only consequence: the instance-wide `git_init` and `git_downgrade` consequences were retired along with the routes that reported on them, and per-Vault Git changes carry their own consequences on `/api/v1/vaults/{vault_id}`.

**Setting keys**, with change class (`instant` applies immediately; `reindex` triggers a background reindex) and kind:

| Key | Class | Kind |
| --- | --- | --- |
| `HATCHDOOR_ARCHIVE_PREFIX` | instant | text |
| `HATCHDOOR_EXCLUDE` | reindex | text |
| `HATCHDOOR_EMBED_LAYERS` | reindex | switch |
| `HATCHDOOR_SIDEBAR_CHANGED_ON_DISK` | instant | switch |
| `HATCHDOOR_SIDEBAR_RECENTLY_VIEWED` | instant | switch |
| `HATCHDOOR_NOTE_WIDTH` | instant | choice: `default`, `wide`, `full` |
| `HATCHDOOR_MCP_ENABLED` | instant | switch |
| `HATCHDOOR_MCP_WRITE_ENABLED` | instant | switch |
| `HATCHDOOR_MCP_RATE_LIMITS_ENABLED` | instant | switch |
| `HATCHDOOR_MCP_ALLOWED_ORIGINS` | instant | text |
| `HATCHDOOR_PUBLIC_URL` | instant | text |
| `HATCHDOOR_MAX_ATTACHMENT_BYTES` | instant | number |
| `HATCHDOOR_MCP_MAX_BASE64_BYTES` | instant | number |
| `HATCHDOOR_UPDATE_CHECK_ENABLED` | instant | switch |
| `HATCHDOOR_USAGE_REPORT_ENABLED` | instant | switch |
| `HATCHDOOR_GIT_SYNC_ENABLED` | instant | mode |
| `HATCHDOOR_GIT_HTTPS_USERNAME` | instant | text |
| `HATCHDOOR_GIT_HTTPS_TOKEN` | instant | secret |
| `HATCHDOOR_GIT_DEBOUNCE_SECONDS` | instant | number |
| `HATCHDOOR_GIT_AUTHOR_NAME` | instant | text |
| `HATCHDOOR_GIT_AUTHOR_EMAIL` | instant | text |
| `HATCHDOOR_GIT_BRANCH` | instant | text |

> [!note]
> The `HATCHDOOR_GIT_*` keys and `HATCHDOOR_EXCLUDE` are legacy: they configured a single-Vault deployment before the Vault registry existed, and releases 2.5.0 to 2.7.x imported them once. This version no longer imports them, and a `PATCH` that sets any of them except the two author keys is refused with `400` and a field error naming the key as retired. They stay in the `GET` response so its shape does not change. Two of them still do something: `HATCHDOOR_GIT_AUTHOR_NAME` and `HATCHDOOR_GIT_AUTHOR_EMAIL` sign the commits of a Vault that has no `commit_identity` of its own. `HATCHDOOR_ARCHIVE_PREFIX` is not legacy: it is the archive folder of every Vault that sets no `archive_folder`. For every other legacy key, the Vault's own fields are the only place the setting lives, and nothing here overrides them: `source` (branch, mode, poll interval), `https_credentials` and `exclude_patterns`.

## MCP transport

| Method | Path | Purpose |
| --- | --- | --- |
| GET | `/mcp` | Always `405`; MCP is POST-only. |
| POST | `/mcp` | JSON-RPC 2.0 Streamable HTTP MCP endpoint. See [[MCP tools reference]] for every tool, and [[Connect your agent]] for client setup. |

## Who can open a Vault

A signed-in caller reaches the Vaults they own and the ones shared with them. [[How to share a Vault#Who can do what]] says what each level allows. A collection read with `scope` `all` answers for those alone. An agent key reaches the Vaults of its person, or the ones picked for it, at the lower of the two levels.

- A Vault the caller cannot reach answers `404 vault_not_found` on every route, as a `vault_id` that does not exist does.
- A Vault they reach without the level for what they asked answers `403 vault_access_too_low`.

| Method | Path | Purpose |
| --- | --- | --- |
| PUT | `/api/v1/vaults/{vault_id}/access/{person_id}` | Share the Vault with a person, or change what they can do with it. Body: `{"level": "read"\|"read_write"}`. `204`. For its owner and the admins. An admin gives themselves access with their own `person_id`. |
| DELETE | `/api/v1/vaults/{vault_id}/access/{person_id}` | End a person's access. `204`. For its owner and the admins, and for the person themselves, who leaves the Vault that way. |
| PUT | `/api/v1/vaults/{vault_id}/access/groups/{group_id}` | Share the Vault with a group, or change what everyone in it can do. Body and answer as for a person. For its owner and the admins. |
| DELETE | `/api/v1/vaults/{vault_id}/access/groups/{group_id}` | Stop sharing the Vault with a group. `204`. For its owner and the admins. |

| Status | `code` | When |
| --- | --- | --- |
| `403` | `vault_access_too_low` | The caller reads the Vault, and this needs **Read and write**, or its owner or an admin. |
| `403` | `not_an_admin` | Only an admin can do this, such as giving a Vault to somebody else. |
| `403` | `vault_folder_needs_admin` | Somebody who is not an admin named a folder on the server, to add a Vault there or to point theirs at it. |
| `404` | `person_not_found` | Nobody on this server has that `id`. |
| `404` | `group_not_found` | No group on this server has that `id`. |
| `404` | `vault_not_shared` | The person or the group has no share of this Vault that could end. A person who gets in through a group has none of their own. |
| `409` | `owns_the_vault` | The person owns the Vault, so they are not in the list to change or take out. |

## Vault collection management

`/api/v1/vaults` and Vault-control routes. Every mutation here uses optimistic concurrency: read `registry_revision` from `GET /api/v1/vaults` first, and pass it back as `expected_registry_revision`. A stale value is rejected, so one change never overwrites another.

| Method | Path | Purpose |
| --- | --- | --- |
| GET | `/api/v1/vaults` | List every Vault the caller reads, plus `registry_revision`/`collection_revision`. An admin also gets the Vaults they manage and cannot read, under `unreadable_vaults`, which only an admin's answer has. On a demo the `capabilities` block is rewritten for a visitor (see below). With a demo person the list is that person's, without folder paths and Git addresses. With nobody picked it has only enabled Vaults, and no `source`. |
| POST | `/api/v1/vaults` | Add a Vault, which the caller then owns. Anyone who is signed in can add one with a `new_folder` or `managed_git` source, and only an admin one with a folder that is on the server already. Body: `CreateVaultRequest` (below). `201` with the new definition. |
| GET | `/api/v1/vaults/events` | Server-Sent Events stream of collection-revision changes (`vault-collection-revision` events carrying `collection_revision`, affected `vault_ids`, and a change `category`). It names only Vaults the caller reaches. Carries no Note content. |
| PATCH | `/api/v1/vaults/{vault_id}` | Replace a Vault's whole definition. Resend every field you want to keep. Body: `EditVaultRequest`. |
| DELETE | `/api/v1/vaults/{vault_id}` | Remove a Vault for everyone. Deletes no files, checkout or Git history. It is kept among the [[#Removed Vaults\|removed Vaults]], with its settings and its stored credentials, until an admin brings it back or deletes its files. |
| PUT | `/api/v1/vaults/{vault_id}/owner` | Give a Vault to another person, for admins, and move its folder into their home folder. See [[#Give a Vault to another person]]. |
| POST | `/api/v1/vaults/{vault_id}/enable` | Enable a disabled Vault. Query: `expected_registry_revision`. |
| POST | `/api/v1/vaults/{vault_id}/disable` | Disable a Vault. Same query param. |
| POST | `/api/v1/vaults/{vault_id}/sync` | Request an immediate Git turn, bypassing the poll schedule: a remote sync on a Vault with a remote, a local commit on one that only keeps history. `202` with `{"schedule": "queued"\|"coalesced"}`, or `409`/`503` if the Vault has no Git at all or isn't accepting work. |
| POST | `/api/v1/vaults/{vault_id}/retry` | On a Vault with Git, the same as `sync`, a distinct name for a post-failure retry. On a plain `local` Vault, looks at its folder again now and asks for an Index turn once it can be read: `202` as above, or `503 vault_unavailable` carrying the reason while it still cannot. |
| POST | `/api/v1/vaults/{vault_id}/recovery-branch` | Publish a Two-way Vault's side of a sync conflict to its recovery branch on the remote, so the conflict can be resolved on the Git host. Only while `capabilities.publish_recovery` is true, otherwise `409 capability_unavailable`. `202` with `{"schedule": "queued"\|"coalesced"}`; the outcome appears on the Vault's `recovery_branch` (below). |
| POST | `/api/v1/vaults/{vault_id}/refresh` | Request the Vault's next Index turn (re-scan local Markdown), after looking at a Vault's own folder again. `202`/`409`/`503` as above. |

**`CreateVaultRequest` body:**

```json
{
  "expected_registry_revision": 0,
  "name": "Primary",
  "enabled": true,
  "source": { "type": "local", "path": "/data/vault" },
  "exclude_patterns": [],
  "https_credentials": { "username": "x-access-token", "token": "..." },
  "archive_folder": "90-archive/",
  "commit_identity": { "name": "Hatchdoor", "email": "hatchdoor@example.com" }
}
```

`source` is one of four shapes (`type` discriminates):

- **`new_folder`**: `{ "type": "new_folder" }`, only to add a Vault. Hatchdoor makes a new, empty folder named after the Vault in the caller's home folder, and the Vault is a `local` one from then on.
- **`local`**: `{ "type": "local", "path": "<absolute container path>" }`. Hatchdoor never runs Git for it.
- **`existing_git`**: `{ "type": "existing_git", "repository_path": "...", "repository_url": "...|null", "branch": "...|null", "vault_subdirectory": "...|null", "mode": "local_history"|"pull_only"|"two_way", "poll_interval_secs": 86400 }`. A Git working copy that already exists on disk; Hatchdoor uses it in place. With `local_history`, `repository_path` may also be a plain folder: Hatchdoor creates the repository there when the Vault is added or switched to Local history, with no commit of its own. Enabling a Local history Vault whose repository has gone missing is refused instead. `repository_url` is required for `pull_only`/`two_way`, may be null only for `local_history`.
- **`managed_git`**: `{ "type": "managed_git", "repository_url": "...", "branch": "...|null", "vault_subdirectory": "...|null", "mode": "pull_only"|"two_way", "poll_interval_secs": 900 }`. Hatchdoor clones the repository into a folder named after the Vault in the caller's home folder, and the Vault is listed as an `existing_git` one with `downloaded: true` from then on. On a server without a people folder only an admin can add one: it is cloned into the state folder and stays listed as `managed_git`, with no `local_history` mode (there is always a remote to track). `poll_interval_secs` minimum 60, default 86400. There is no maximum, but the scheduler treats anything beyond ten years as ten years, so a very large value is stored as sent and read back unchanged while still producing a `next_attempt_at` you can read.

**Git schedule fields on a listed Vault.** Alongside the status fields, a Vault whose source has a remote to poll (`managed_git`, or `existing_git` in `pull_only`/`two_way`) carries two optional RFC 3339 UTC timestamps: `last_checked_at`, when its last completed Git turn finished, and `next_attempt_at`, when the next scheduled one is due. Both are absent for a source with no remote and on a demo with nobody picked. They are the supported way to tell a Vault that checked and found nothing from one that has stopped checking, because a fetch that brings nothing new leaves no trace in the repository.

`last_checked_at` reports the last check whether it succeeded or failed, so read it together with `git` and `git_error` rather than as a successful sync: a Vault that cannot authenticate still reports the time it last tried. It is absent until the first check completes, and it survives a restart. It is absent again, until the next check, once the Vault's repository, branch or folder changes, or its Git mode in a way its last check says nothing about, and after a restart or a resume that follows a failure Hatchdoor retries by itself (see [[Vault lifecycle states]]). `next_attempt_at` is present for every Vault with a remote, and a Vault that has never checked is due at once. It follows the live countdown, so it also accounts for a manual sync, a retry backoff, or an edit to the Vault's `poll_interval_secs`. Shortening the interval moves `next_attempt_at` back to one new interval after `last_checked_at`, which may be immediately; lengthening it leaves the pending attempt where it is. A Vault mid-backoff after a failed check keeps the backoff's own timing, so its `next_attempt_at` does not move until a check succeeds.

**A missing folder on a listed Vault.** When a Vault's folder is not there, `activation_error` has the code `vault_path_unavailable`. On a `managed_git` Vault it also carries `"detail": {"kind": "not_in_checkout"}` when the repository is downloaded and the folder set in `vault_subdirectory` is not in it. Without that `detail`, the notes are not downloaded yet: the first download is still running, or `git_error` says what stopped it. A folder that is there but cannot be opened, for a refused permission say, reads `vault_path_unreadable`.

**The `index_turn` field on a listed Vault.** Where the Vault's indexing stands in the instance-wide queue: `running` while its Index turn runs, `waiting` while it is queued behind another Vault's or paused part-way to let one through, and absent when nothing is queued for it. Vaults index one at a time, and a turn that has embedded for about five minutes pauses if another Vault is waiting ([[How indexing and search work#Vaults take turns indexing]]). It is independent of `search`, which keeps saying what the Vault can answer while it waits or runs, and it is present in demo mode too. A Vault that was already searchable reads `search: "stale"` with `capabilities.search: true` for the whole reindex. `search: "indexing"` means a Vault with nothing to search yet.

**Link style fields on a listed Vault.** `GET /api/v1/vaults` also reports the form the Vault writes new links in, so a client adding links can match it: `link_style` is `wikilink` (`[[Note]]`, `![[file.png]]`) or `markdown` (`[Note](Note.md)`, `![](file.png)`), and `link_path_form` is `relative`, `absolute` or `shortest`, the path form a Markdown link takes. `link_path_form` is present whenever `link_style` is, whichever style that is. Both are read from the Vault on every request, from Obsidian's `.obsidian/app.json` when it exists and otherwise from the links the Vault already has; [[Supported Markdown reference#Which link style Hatchdoor writes]] gives the rule. Both are absent for a Vault Hatchdoor cannot read, which is still listed, in demo mode, and in the `vault` a create or edit returns. Hatchdoor never rewrites a client's links into this style. Without an Obsidian settings file, working out the style means checking every note in the Vault and reading the ones that changed since the last listing, so this listing costs more on a large Vault that has none, most of all the first time after a restart.

**The `downloaded` field on a listed Vault.** `true` on an `existing_git` Vault whose folder is a clone Hatchdoor made in a home folder, and absent on any other. Changing its repository, branch or folder sets that clone aside and downloads again, where Hatchdoor would refuse the change on a checkout that somebody else made.

**The `access` field on a listed Vault.** Present for a signed-in caller and for a visitor who looks around as somebody, absent on a demo with nobody picked. `level` is what the caller can do with the notes, `owner`, `read_write` or `read`, and is absent for an admin who cannot read the Vault. `manages` says whether they may share, rename, change, pause and remove it. `owner` is `{"person_id", "sign_in_name", "you"}`, absent while the Vault has no owner, and `shared_with` lists everyone else with access as the same fields, their `level`, and `joined`, `false` for someone who never signed in. A group in that list has `group_id`, `name`, `level` and `people`, each person in it with the same fields, in place of the fields of a person. Someone who gets in several ways has the highest level, and `level` of the Vault already counts the caller's groups. A caller who does not manage the Vault gets no `source`, no `commit_identity`, no `archive_folder`, no `recovery_branch`, an empty `exclude_patterns`, `credential_configured` as `false` and no error details.

**The `capabilities` block on a listed Vault.** Nine booleans: `browse`, `search`, `mutate`, `pull`, `push`, `retry`, `commit`, `sync`, `publish_recovery`. On a normal instance they are derived from the Vault itself, whether its directory is readable and writable, whether its source has a remote to pull or push, whether a failure is worth retrying, and `search` only while the Vault is `active`. For a signed-in caller, what their access does not allow is `false` as well. `commit` (this Vault keeps Git history of its own: `local_history` or `two_way`) and `sync` (this Vault has a remote: `pull_only` or `two_way`) come from the Vault's definition rather than its current status, unlike `pull` and `push`, so they keep their answer while the Vault is failing. Between them they say whether `POST .../sync` will do anything and which of the two things it will do. `publish_recovery` is true for a Two-way Vault whose `git_error` is `managed_git_conflict`, and is the one state `POST .../recovery-branch` accepts. To find out whether this caller may write, read `GET /api/v1/vaults/{vault_id}/write-capabilities`, which answers for the caller and is what the Web UI gates its write controls on.

**The `recovery_branch` field on a listed Vault.** Present once a recovery branch has been requested for the Vault's current conflict, and cleared by the first sync that goes through. `branch` is `hatchdoor-recovery/<configured branch>/<vault_id>`; `published_commit`, `conflicting_commit` (the remote side of the conflict) and `published_at` describe the last publish; `error` says why the latest request published nothing, with the earlier publication's fields left in place. Its codes are `managed_git_recovery_diverged` (someone added commits to the branch, so Hatchdoor left it alone), `managed_git_recovery_push_rejected` (the remote refused the branch, with its reason), `managed_git_file_too_large` (the branch would carry a file of 2 GiB or more that Hatchdoor cannot read), `managed_git_authentication_failed`, `managed_git_remote_unreachable`, and `capability_unavailable` (the conflict had already cleared). Hatchdoor only ever fast-forwards this branch, never touches the configured branch while publishing, and never deletes a branch. The field is held in memory, so a restart clears it until the next publish. Absent in demo mode.

In demo mode the block answers the visitor's question instead. `mutate`, `pull`, `push`, `retry`, `commit`, `sync` and `publish_recovery` are always `false`, because every route behind them refuses with `403 demo_read_only`. `browse` and `search` keep their derived values, since those reads do work on a demo, so a Vault that is unavailable still reports both as `false`. `local_content` is unchanged and still describes the directory: a demo Vault on a writable directory reports `read_write` next to `mutate: false`, the same pairing a pull-only Git Vault has on any instance.

`https_credentials`, `archive_folder`, and `commit_identity` are all optional; omitted, the server-wide defaults apply (`HATCHDOOR_GIT_HTTPS_*`, `HATCHDOOR_ARCHIVE_PREFIX`, `HATCHDOOR_GIT_AUTHOR_*`). Credentials embedded in `repository_url` are rejected. Send them in `https_credentials`.

`path` and `repository_path` are an admin's. An owner who is not one gets their Vault's `source` without them, and leaves them out of an edit, which then keeps the folder. Naming a folder is refused with `403 vault_folder_needs_admin`, whether or not it exists.

`EditVaultRequest` is the same shape, plus `vault_id` in the path and `confirm_identity_change: bool`. It replaces the whole definition: `name` and `source` are required on every edit, and omitting `exclude_patterns`, `archive_folder`, or `commit_identity` clears the stored value rather than preserving it. The one exception is `https_credentials`, which takes an explicit `{"action": "keep"}` / `{"action": "remove"}` / `{"action": "replace", "username": "...", "token": "..."}` so an edit never has to resend a secret to keep it. An identity change on a Vault that Hatchdoor downloaded, a `managed_git` one or one with `downloaded: true`, sets the old checkout aside first and reports it in the reply's optional `retired_checkout` (`archive`, `committed`, `unpushed_commits`); when the old checkout's notes cannot be committed, that checkout no longer matches what Hatchdoor cloned, or an earlier move of it has not ended yet, the edit is refused with `409 checkout_set_aside_failed` and nothing changes. Once saved, the Vault clones the new source as soon as it is enabled again. See [[How to set up a Git-backed Vault#Editing an existing Vault's Git settings]].

These refuse a Vault that needs a home folder:

| Status | `code` | When |
| --- | --- | --- |
| `409` | `no_people_folder` | The server has no people folder, or a Vault is in its place. `message` has the line to add to the setup file, or names that Vault to an admin. |
| `400` | `vault_name_is_no_folder_name` | A new folder would be named after the Vault, and its name cannot be that of a folder. The rules are those of `name` under [[#Make a new folder]]. |
| `409` | `vault_folder_taken` | The home folder already has something with that name, in these or other capitals. |
| `409` | `people_folder_not_writable` | Hatchdoor may not write in the people folder or the home folder. `message` has the command that puts it right, for an admin. |
| `400` | `vault_folder_is_a_home` | An admin named the people folder or a home folder itself. A folder inside a home folder is fine. |

### Give a Vault to another person

`PUT /api/v1/vaults/{vault_id}/owner`, for admins. Body: `{"expected_registry_revision", "person_id"}`. The answer is that of an edit, and comes once the folder is in its new place, which takes as long as the copy when that is on another disk or mount. The Vault is off meanwhile. Everyone it is shared with keeps it, the old owner has what a group gives them, and a share the new owner had of their own ends. `left_behind` in the answer is there only when some of the old folder could not be removed after a copy, and says where that is.

Beside the codes above, these refuse, and leave the Vault and its owner as they were:

| Status | `code` | When |
| --- | --- | --- |
| `404` | `person_not_found` | Nobody on this server has that `id`. |
| `409` | `not_joined` | The person has not used their invite link yet. |
| `409` | `owns_the_vault` | They own it already. |
| `409` | `vault_folder_on_the_move` | The folder is being moved or deleted right now. Every other change to that Vault gets this answer too. |
| `409` | `vault_folder_unavailable` | The folder is not there. |
| `409` | `vault_folder_holds_another` | Another Vault, or a removed one, is inside the folder, so it would go along. Or the folder is inside that of another Vault. |
| `409` | `vault_is_part_of_a_repository` | The Vault is one part of a larger Git repository that Hatchdoor did not clone. |
| `500` | `vault_folder_not_moved` | The disk refused, or an earlier move of this folder has not ended yet. `message` says why. |

### Removed Vaults

For admins. A Vault that was removed is kept here until its files are deleted, it is back, or its folder is gone and an admin takes it off the list.

| Method | Path | Purpose |
| --- | --- | --- |
| GET | `/api/v1/removed-vaults` | The removed Vaults, the last one first, as `{"registry_revision", "vaults": [...]}`. Each has `vault_id`, `name`, `removed_at`, `owner` (`{"person_id", "sign_in_name"}`, or `null` when the owner was removed too), `folder`, and `folder_present`, `false` when that folder is not on the server. |
| POST | `/api/v1/removed-vaults/{vault_id}/bring-back` | Put it on the list again, with the same `vault_id`, its settings and its owner. Nobody else has access until it is shared again. Body: `{"expected_registry_revision"}`. The answer is that of an edit. Refused with `409 duplicate_vault_name` or `409 vault_path_overlap` while another Vault has its name or its folder. |
| POST | `/api/v1/removed-vaults/{vault_id}/delete-files` | Delete its folder and everything in it, for good. Body: `{"proof"?}`, which works as it does [[#Your own sign-in\|for your own sign-in]]. `204`. Another removed Vault on the same folder goes with it. |
| DELETE | `/api/v1/removed-vaults/{vault_id}` | Take it off this list, with the settings kept for it, once its folder is gone from the server. `204`. While the folder is there it is refused with `409 vault_folder_is_there`. |

A deletion is refused with `vault_folder_unavailable`, `vault_folder_holds_another`, `vault_is_part_of_a_repository` and `vault_folder_on_the_move` as above. `500 vault_files_not_deleted` means that the disk refused part of it, or that an earlier move of its folder could not be ended first: the Vault stays in the list, so it can be tried again.

## Folders under the Vault mount

| Method | Path | Purpose |
| --- | --- | --- |
| GET | `/api/v1/folders?path=<relative>` | List the folders directly inside one folder under the Vault mount, so a Vault can be picked instead of typed. Without `path` it lists the mount itself. |
| POST | `/api/v1/folders` | Make one new, empty folder inside a folder under the Vault mount. See [[#Make a new folder]]. |

The mount is the folder `VAULT_PATH` names: `/data/vault` in the stock Compose file, `./vault` when unset. `path` is relative to it, with `/` between folder names.

```json
{
  "root": "/data/vault",
  "root_found": true,
  "path": "",
  "markdown": { "count": 214, "at_least": false },
  "vault": null,
  "folders": [
    {
      "name": "Work",
      "path": "Work",
      "markdown": { "count": 180, "at_least": false },
      "vault": { "vault_id": "4f1c...", "name": "Work" },
      "has_subfolders": true
    }
  ],
  "skipped_invalid_names": 0
}
```

- `root` is the mount as an absolute path inside the container, as `VAULT_PATH` names it, made absolute but not resolved through symlinks. Join it and a folder's `path` with `/` to get the `path` that `POST /api/v1/vaults` takes for a `local` source.
- `markdown` counts the `.md` notes in a folder and every folder below it. Each listed subfolder's count stops at 10,000 notes, and a listing stops counting after about two seconds, so a folder late in the list can come back as `at least 0`. When either limit cut a count short, `at_least` is `true` and the real number is higher. The top-level `markdown` is the listed folder's own notes plus its subfolders' counts, so it can pass 10,000, and a mount that is itself one notes folder shows its notes there.
- `vault` names the registered Vault whose folder is exactly this one, or is `null`.
- `has_subfolders` says whether opening the folder would list anything. It is `true` when counting stopped before Hatchdoor could tell.
- `skipped_invalid_names` counts folders left out because their names are not valid UTF-8.
- When the mount folder does not exist, the answer is `200` with `root_found: false` and no folders.

The listing never returns file names or file contents and changes nothing on disk. It never follows a symlink, so a symlinked folder is left out and a symlink cannot lead outside the mount. Hidden folders (`.git`, `.obsidian`, `.trash` and other names starting with a dot) are left out, as is any folder that holds Hatchdoor's own state, which the registry would refuse as a Vault anyway.

| Status | `code` | When |
| --- | --- | --- |
| `400` | `folder_outside_root` | `path` starts with `/` or contains `..`. |
| `404` | `folder_not_found` | Nothing the listing would show is at `path`: it is missing, a file, a symlink, hidden, or holds Hatchdoor's state. |
| `422` | `folder_unreadable` | The folder exists but Hatchdoor has no permission to read it. |

### Make a new folder

`POST /api/v1/folders` makes one new, empty folder, so a Vault can be started without a shell. Beside this, Hatchdoor makes folders only in the people folder.

```json
{ "parent": "Work", "name": "Journal" }
```

- `parent` is the folder to make it in, relative to the mount like `path` above. Leave it out, or send `""`, for the mount itself. It must be a folder the listing shows.
- `name` is the new folder's name: one path segment, kept as sent. It cannot be empty, be longer than 255 bytes, start with a dot, start or end with a space, or contain `/`, `\` or a control character.
- Unknown fields are refused, so there is no way to ask for a chain of folders.

The answer is `201` with the new folder in the shape the listing uses:

```json
{
  "name": "Journal",
  "path": "Work/Journal",
  "markdown": { "count": 0, "at_least": false },
  "vault": null,
  "has_subfolders": false
}
```

Join the listing's `root` and this `path` to get the `path` for `POST /api/v1/vaults`. Creating the Vault is a separate request and is unchanged: it still refuses a folder that does not exist.

Exactly one directory is made and nothing is written into it. The parent is reached without following a symlink. A folder is never made inside a registered Vault, and an existing folder is never reused. Hatchdoor does not delete or rename folders in the listing, so a folder made and then not used stays on disk. This route is not available over MCP.

| Status | `code` | When |
| --- | --- | --- |
| `400` | `folder_name_invalid` | `name` breaks a rule above, or names a folder that holds Hatchdoor's own state. |
| `400` | `folder_outside_root` | `parent` starts with `/` or contains `..`, or resolves outside the mount. |
| `404` | `folder_mount_not_found` | The mount folder does not exist. It is not created. |
| `404` | `folder_parent_not_found` | Nothing the listing would show is at `parent`: it is missing, a file, a symlink, hidden, or holds Hatchdoor's state. No parent folder is created. |
| `409` | `folder_name_taken` | A folder, file or link with that name is already there. |
| `409` | `folder_inside_vault` | `parent` is a registered Vault or sits inside one, or the new folder would be a registered Vault's own missing folder. |
| `422` | `folder_not_writable` | Hatchdoor could not write to `parent`: it is read-only, or the process lacks permission. |
| `422` | `invalid_request_body` | The body is not the JSON object above. |
| `503` | `folder_vaults_unknown` | Hatchdoor cannot read its Vault registry, so it cannot tell whether `parent` belongs to a Vault. Nothing is made. |

## Demo visit counting

| Method | Path | Purpose |
| --- | --- | --- |
| GET | `/api/v1/demo/analytics` | Demo mode only. The Umami script the demo counts its visits with, from `HATCHDOOR_DEMO_UMAMI_SCRIPT` and `HATCHDOOR_DEMO_UMAMI_WEBSITE_ID`, or `null` when it counts nothing. The app asks once per page load and adds the script itself. `Cache-Control: no-store`. |

```json
{ "umami": { "script": "https://umami.example.com/script.js", "website_id": "00000000-0000-0000-0000-000000000000" } }
```

## What's new

| Method | Path | Purpose |
| --- | --- | --- |
| GET | `/api/v1/whats-new` | Which version runs, which ran before it, and the release highlights up to the running version, from [[What's new]]. `Cache-Control: no-store`. |

```json
{
  "version": "2.8.0",
  "previous_version": "2.7.0",
  "fresh_install": false,
  "releases": [
    {
      "version": "2.8.0",
      "date": "2026-10-20",
      "highlights": [
        {
          "text": "Installs on 2.4.x or earlier must upgrade to a 2.5.0 to 2.7.x release first.",
          "action_needed": true,
          "link": {
            "label": "Install Hatchdoor with Docker Compose",
            "page": "get-started/install-hatchdoor-with-docker-compose",
            "heading": null
          }
        }
      ]
    }
  ]
}
```

- `version` is the running version as the binary reports it. A development build that was built with its commit adds ` (dev <commit>)`; a release never does.
- `previous_version` is the version this instance ran before the current one, or `null` when it has run no other. An install that was already set up before it started keeping this record counts as coming from `2.7.0`, unless it runs 2.7.0 itself.
- `fresh_install` is `true` when the instance was first started with no Vault list and no stored settings and still runs the version it started on. It turns `false` at its first upgrade.
- `releases` lists every release up to and including the running version, newest first, fresh install or not. The browser decides which are new to it: those newer than the version it last showed What's new for, or with no such record those after `previous_version`, and none on a fresh install. Each highlight's `text` is Markdown. `action_needed` lines come first, and `link`, when present, names the manual page (`read_docs` and `/docs/<page>.md` take the same name) and heading that explain it.

Hatchdoor keeps the version record in `instance.json`, beside the Vault list in its state folder. It updates the record once at startup, and only when the version changes. Deleting the file makes the next start count as an upgrade from `2.7.0` when a Vault list or settings exist, and as a fresh install otherwise.

## Vault-scoped content: one Vault

Every route below is a read, and in demo mode it answers without a sign-in. Note content and hashes come directly from the live file, so indexing lag never applies to them. Links are kept until Hatchdoor notices a file change; detailed statistics and saved-query rows use the published index.

| Method | Path | Purpose |
| --- | --- | --- |
| GET | `/api/v1/vaults/{vault_id}/notes/{slug}` | Full note by slug: content, content hash, `metadata` (the frontmatter's `tags`, `aliases` and remaining keys under `properties`, or `null` when the frontmatter does not parse, in which case the note is still returned), and `saved_queries`, the note's saved queries by name (`null` for an unnamed one), never evaluated. `404` if absent, `413` with `note_too_large` if the file is larger than 8 MiB, `503` with `note_unreadable` and `retryable: false` if it is not valid UTF-8 or not a regular file. |
| GET | `/api/v1/vaults/{vault_id}/notes/{slug}/links` | Outgoing/incoming links for one note. |
| GET | `/api/v1/vaults/{vault_id}/notes/{slug}/download` | Download the note as a file (`Content-Disposition: attachment`). A note that embeds local images or PDFs, or links to a PDF, comes back as a `.zip` holding the Markdown and those files, each once, with the links rewritten to point inside it; otherwise it is plain Markdown. A file is found by every form the app shows it in: its name alone, a path from the top of the Vault or a path from the note's own folder. The file, and the files inside a zip, keep the note's and attachments' names in any script; `Content-Disposition` carries the name in `filename*` and an ASCII stand-in in `filename`. In demo mode the zip carries only assets the asset route below would serve, so an image under a demoted layer or an excluded folder is left out, the same as a file that does not exist: its link is kept as written, or as plain text when it is a `[[plan.pdf]]` link. `413` if the export exceeds the server's download size limit, or with `note_too_large` if the note itself is larger than 8 MiB. |
| GET | `/api/v1/vaults/{vault_id}/notes/{slug}/saved-queries` | Every saved query in the note (each fenced `base` block), evaluated against that note's own Vault now. Wrapped in the same `{scope, collection_revision, partial, participants, data}` envelope as the collection reads, because the definitions come from the live Markdown but the rows come from the Vault's index; `participants` says whether that index is current. `data` is `{"vault_id", "slug", "queries": [...], "marker_problems": [...]}`, queries in document order. Each query carries `source` (the block's text), `name` when a usable `<!-- hatchdoor-query: name -->` marker precedes it (a name two blocks share appears on both and is listed under `duplicate_name` below, which means it addresses neither), and a `status`: `populated` with `columns` (`{id, label}`), `rows` (`{vault_id, title, slug, relative_path, cells}`, at least one, one cell per column, `null` where the note lacks the property) and `truncated` (`{reason: "definition_limit" or "ceiling", shown}`) when rows were held back; `empty` with `columns` when the definition was read and evaluated and no note qualified; `refused` with a `construct` (the part it could not use, such as `daysUntil()` or `YAML`) and a `message` naming it; or `stopped` with a `message` when evaluating would pass Hatchdoor's limits (the note's saved queries together scan at most 20,000 notes, and a note holds at most 10). `populated` and `empty` may carry `ignored`, a list of `{instruction, message}` for presentation instructions that were not carried out (`groupBy`, `summaries`, a view type other than `table`); the rows are complete without them. Each marker problem has a `problem` and a `message`: `orphaned` (`name`, `line`) for a marker with no `base` block after it, `unusable_name` (`name`, `query`) for a name that is not a slug, whose block is then unnamed, and `duplicate_name` (`name`, `queries`) when several blocks claim one name, which then names none of them. `query` and `queries` are positions in `queries`. No marker problem changes a row. Nothing computed here is written to the note or indexed. `404` if the note is absent. |
| GET | `/api/v1/vaults/{vault_id}/resolve?target=...` | Resolve one wikilink target to a slug. `{"vault_id": "...", "slug": "...|null"}`. |
| POST | `/api/v1/vaults/{vault_id}/resolve-batch` | Resolve many targets at once. Body: `{"targets": [...], "asset_targets": [...], "note_link_targets": [...], "note_path": "...|null"}` (the three lists capped at 200 combined). `targets` are wikilink targets, resolved by path or title. `asset_targets` are paths to files, decoded: a `%20` in one is not read as a space, and a `#page=3` at the end is ignored unless a file has that very name. `note_link_targets` are Markdown note-link destinations as written, such as `../20-projects/Beacon%20Launch.md`, resolved by path and answered in `note_link_results`, shaped like `results`. `note_path` anchors asset and Markdown note-link resolution to that note's folder, and breaks a tie between same-named notes in favour of the one nearest it. `/resolve` breaks that tie from the Vault root. |
| GET | `/api/v1/vaults/{vault_id}/assets/{*path}` | Serve one contained asset or attachment file, with extension allowlisting and traversal containment. An Obsidian canvas (`.canvas`) is served as `application/json` with `Content-Disposition: attachment`, so a browser saves it. `400 invalid_asset_path` for a path no file can have, such as one with a NUL byte, a `..` or a name too long for the filesystem; `404 asset_not_found` for a path that names nothing, such as one running through a file (`note.md/x.png`). |
| GET | `/api/v1/vaults/{vault_id}/write-capabilities` | `{"vault_id", "enabled", "atomic_compare_and_swap", "atomic_swap_warning_index", "warnings": [...]}`: whether the Web UI's write controls should be shown, and why not if disabled (a folder Hatchdoor cannot write to, a source that takes no changes, or a caller who may only read the Vault). `atomic_compare_and_swap` is `true` when this Vault's filesystem can commit a save as one atomic swap, `false` when saves work through the weaker check-then-rename path, and `null` when the filesystem could not be asked. It answers for the filesystem, not for whether the Vault is writable, so a read-only Vault is never `false` on that account. When it is `false` and `enabled` is `true`, `warnings` gains one sentence saying a change made in another editor mid-save is overwritten rather than refused. `atomic_swap_warning_index` is the zero-based position of that sentence in `warnings`, or `null` if absent. The browser uses it to remember a dismissal for that Vault. |
| GET | `/api/v1/vaults/{vault_id}/stats/detail` | Detailed, exact statistics for this one Vault, more than the collection statistics below carry, including layer diagnostics. `activity_by_month` is six calendar months, oldest first, each with a `created_count` of the notes whose created date falls in it: a `created` property, else the commit that first added the note in a Git-backed Vault, else the file's modification time. `created_date_status` is `complete`, `estimated` (some Git dates were unavailable) or `reading` (history is still being read; ask again shortly). |

## Vault-scoped content: one-or-all

`{scope}` is either one canonical Vault ID or the literal `all`. Also reads, also demo-safe.

| Method | Path | Purpose |
| --- | --- | --- |
| GET | `/api/v1/vaults/{scope}/tree` | Folder/note tree, grouped per Vault. Always the whole tree. Only the MCP tool `get_tree` can narrow it with `folder`, `max_depth` and `include_notes`. Each folder carries `note_count`, the notes held directly inside it; the notes themselves carry `title` and `slug` but no `vault_id`, because the tree around them already names its Vault. A folder that holds Obsidian canvases also carries `files`, one `name` and Vault-relative `relative_path` per `.canvas` file, which the asset route below serves; a folder without any leaves `files` out. |
| GET | `/api/v1/vaults/{scope}/recent?limit=` | Recently modified notes, flattened across Vaults, latest first; notes changed at the same moment are ordered by Vault, then by slug. `limit` is at least 1, default 5, with no upper bound, so a longer list always opens with the shorter one. `total` counts every note in the Vaults that answered, whatever the `limit`. The MCP tool `recently_modified` stops at 25 and gives no total. |
| GET | `/api/v1/vaults/{scope}/stats` | Short statistics for each Vault. For the detailed, exact version see `stats/detail` above. |
| GET | `/api/v1/vaults/{scope}/graph` | Note-link graph, grouped per Vault; edges never cross a Vault boundary. |
| GET | `/api/v1/vaults/{scope}/search?q=&mode=&limit=&per_note_cap=&layers=` | One global ranking flattened across every usable participant. Each result's `content` is the matched chunk, with code between ` ``` ` lines (the opening one carries the block's language) so a client can leave code out of a snippet. `mode` is `semantic` (default) or `keyword`. `limit` is clamped to 1 to 50 (default 10) and `per_note_cap` to 1 to 10 (default 2). `layers` is a comma-separated list of layer names, or `all`/`default`; a demo instance always sees the default surface regardless of this parameter. Each result's `score` runs 0 to 1: in semantic mode it is the cosine similarity between the query and the chunk, so it can be compared across searches; in keyword mode it is relative to the best hit of that search, which scores 1. A query that is a single `#tag` (letters, digits, `-`, `_` and `/` after the `#`) runs as a tag match whatever `mode` was requested: every hit scores 1 and the response reports `"mode": "tag"`. Every other query reports the mode it asked for. `tag` is never accepted as a requested mode. A semantic answer over the default surface, with the built-in Gemma model, also carries `close_match`: an object keyed by Vault ID, `false` when nothing in that Vault is nearer to the query than meaningless text gets, which includes a Vault with nothing to search. It never affects `results`. A Vault with no entry was not compared: it could not be, or it has no result in the answer while another Vault has a close match. The field is absent when no Vault was compared, as in the first second or two after a start, and the MCP `search_notes` tool does not return it. |

Keyword search uses only the first 8,192 bytes of `q`, cut between characters, and the first 64 distinct terms. Duplicate terms are ignored without regard to case. Its SQLite work has one 750 ms deadline; exceeding it returns `search_unavailable` with a time-limit message. See [[How indexing and search work]]. A word in Chinese, Japanese, Korean or Thai is searched as its overlapping character pairs, using at most its first 24 characters.

## Vault-scoped mutations

Content-changing routes. They need a sign-in, and are refused with `403 demo_read_only` in demo mode rather than a bare `401`. Every mutation except create and `undo-delete` takes `expected_content_hash`, read from a prior `GET .../notes/{slug}`. A stale hash is rejected, so a save never overwrites an edit made in between.

That rejection is unconditional. What depends on the filesystem is the narrower race: on a Vault reporting `atomic_compare_and_swap: false`, a change landing between the hash check and the replacement is overwritten instead of reported, because the save is two steps there rather than one. Read `GET .../write-capabilities` to know which kind of Vault you are writing to. The field answers for saves: on a FAT32 disk with Linux 6.0 or later it is `true`, but a rename, move, archive or delete takes the two steps, and only the server log says so.

A slug can change hands. When a note with the same name appears in a folder that sorts earlier, it takes the slug, and the note that had it gets `-2`. Keep file names unique when an address must stay put ([[Supported Markdown reference#Wikilinks]] has the full rule). Two notes with the same text have the same hash, so the hash cannot tell them apart. The `PUT` below takes `expected_relative_path` for that case. Send the `relative_path` you read: if the slug now names a different file, the save is refused with `409 note_moved`, not retryable, and nothing is written.

| Method | Path | Body | Purpose |
| --- | --- | --- | --- |
| POST | `/api/v1/vaults/{vault_id}/notes` | `{"relative_path", "content"}` | Create a note. |
| PUT | `/api/v1/vaults/{vault_id}/notes/{slug}` | `{"content", "expected_content_hash", "expected_relative_path"?}` | Replace a note's content. `expected_relative_path` is optional: send the `relative_path` the read returned, and the save is refused with `409 note_moved` if the slug now names another file. |
| PATCH | `/api/v1/vaults/{vault_id}/notes/{slug}/rename` | `{"new_title", "expected_content_hash"}` | Rename a note (keeps its folder). |
| PATCH | `/api/v1/vaults/{vault_id}/notes/{slug}/move` | `{"target_folder", "expected_content_hash"}` | Move a note to another folder (keeps its title). |
| PATCH | `/api/v1/vaults/{vault_id}/notes/{slug}/move-rename` | `{"target_relative_path", "expected_content_hash"}` | Move and rename in one step. |
| PATCH | `/api/v1/vaults/{vault_id}/notes/{slug}/archive` | `{"expected_content_hash"}` | Move a note under the Vault's archive folder. |
| DELETE | `/api/v1/vaults/{vault_id}/notes/{slug}` | `{"expected_content_hash"}` | Move a note to the Vault's trash. Links to it stay in the other notes as written. |
| POST | `/api/v1/vaults/{vault_id}/undo-delete` | `{"trashed_path"}` | Take back a delete made with the route above. Send the `trashed_path` it returned, unchanged. |
| POST | `/api/v1/vaults/{vault_id}/attachments` | `multipart/form-data`: `target_relative_path`, `file` | Import an attachment file. Accepts a sign-in **or** an agent key with read and write, unlike other mutations, so an MCP agent can use it. |

Creating, renaming or moving a note to a note name, folder name or path the file system finds too long is refused with `400 invalid_write_input`, and nothing is written. Most file systems take names of up to 255 bytes, `.md` included.

All of the above (except attachment upload) return `VaultWriteOutcomeResponse`: `{"vault_id", "ok", "slug", "relative_path", "content_hash", "quality_warnings": [...], "rewritten_notes", "moved_assets", "trashed_path", "layer"}`. `rewritten_notes` counts other notes whose links, wikilinks or Markdown note links, were rewritten to follow a rename or move, and on a delete the notes whose references to an attachment now in the trash were; `quality_warnings` flags things like a missing heading, not hard failures. Attachment upload returns `VaultAttachmentOutcomeResponse`: `{"vault_id", "ok", "attachment", "rewritten_notes", "trashed_path", "cleanup_warning"}`. A rename, move, archive or delete that would have to rewrite a link in a note that is not valid UTF-8 text answers `409` with the code `link_rewrite_unsupported`, writes nothing, and names every such note in its `message`.

`undo-delete` puts the note back at its old path with the attachments that went to the trash with it, and restores the references the delete changed. In a note edited since the delete, only references to the returned files change, and a name alone that a returned file would take over from another of the same name; one that cannot be changed is left alone and named in `quality_warnings`. A link that would miss its file, because the file moved through Hatchdoor since the delete or another file of its name now answers first, is written to reach it where it is now. When a file the returned note names is gone, the note still comes back, and `quality_warnings` names the note and the file. It never overwrites a file. When something else is at one of the old paths it answers `409 write_conflict`, changes nothing, and names that path and the note's place in the trash; free the path and send the same request again. It answers `409 undo_unavailable`, also changing nothing, when the server cannot undo the delete any more. The server remembers the last 20 deletes made through this API in each Vault, in memory only, so a restart forgets them, and a note deleted by an agent is never among them. It also cannot undo once the trashed file is gone or was edited in the trash.

## Transfer links

Transfer links are minted over MCP, never by these routes: `get_attachment` returns a download link and `create_upload_link` an upload link (see [[MCP tools reference]]). Both address one path on this route and carry `expires`, a `signature`, for uploads `overwrite` and `nonce`, and for a link that replaces a note `expected_content_hash`, in the query string. Send them exactly as given, with no `Authorization` header.

| Method | Path | Body | Purpose |
| --- | --- | --- | --- |
| GET | `/api/v1/vaults/{vault_id}/transfers/{*path}` | none | Download the attachment a download link names. Answers like the asset route, held to `HATCHDOOR_MCP_MAX_BASE64_BYTES` and the MCP rate quota (`429` with `Retry-After`). Usable any number of times until it expires. |
| POST | `/api/v1/vaults/{vault_id}/transfers/{*path}` | `multipart/form-data`: `file`, and optionally `target_relative_path`, which must match the link | Upload one file to the path an upload link names, under `HATCHDOOR_MAX_ATTACHMENT_BYTES`. Returns `VaultAttachmentOutcomeResponse`, or `VaultWriteOutcomeResponse` when the path ends in `.md` and the file becomes a note. Usable once. |

Refusals are `403` with a stable `code`: `transfer_link_invalid` (any other path, Vault, or target; a tampered link; a link from before a restart; a link whose agent key was cancelled or has ended), `transfer_link_expired` (five minutes after minting), `transfer_link_spent` (an upload link's second use), `mcp_disabled` (MCP is off), `mcp_write_disabled` (an upload while MCP writes are off), and `vault_access_too_low` (an upload when the key no longer has read and write). A link whose key no longer reaches the Vault answers `404 vault_not_found`, as for a Vault that does not exist. An upload whose target appeared after the link was minted, when replacing was not allowed, is `409 write_conflict`, and so is a note upload whose note no longer has the hash the link was minted with. A note upload that is not UTF-8 or contains a NUL byte is `400 invalid_write_input`.

---

Related: [[MCP tools reference]] · [[Connect your agent]] · [[Understand where your data lives]]
