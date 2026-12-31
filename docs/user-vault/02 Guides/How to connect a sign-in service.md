---
tags: [type/how-to, topic/people]
---

# How to connect a sign-in service

A sign-in service is a program of your own where people sign in once for several apps, such as Pocket ID, Authelia, Keycloak or authentik. Connect one, and the sign-in page gets a button under the password: **Sign in with Pocket ID**. You do not need one. Everybody can go on signing in with a password.

It lets in only people you added to Hatchdoor. Somebody else with an account there sees a page that says nobody added them, and Hatchdoor makes no person for them. So [[How to add people and choose admins#Add a person|add people first]], as always. Each of them then connects their own account, or picks the service on their invite link.

You need to be an admin of Hatchdoor and of the service. The service has to speak OpenID Connect, which all four do, at an address that starts with `https://`.

## Connect it

1. In Hatchdoor, open **Settings** → **Security** → **No outside sign-in service** and select **Connect one**. Keep that page open.
2. In the service, add an app (most call it a *client*), and copy the address under **Where people come back to** into it. If people open Hatchdoor at more than one address, such as one at home and one from outside, add each of them, ending in `/auth/callback`. If the service has a field for a sign-out address, often called *back-channel logout*, copy the second address into that: [[#Sign out there, and you are signed out here]].
3. The service gives you a **client ID** and a **client secret**. Copy both into Hatchdoor, with the address of the service and the name you want on the button.
4. Type the code from your phone and select **Connect**. Hatchdoor asks the service who it is, and says so when nothing answers there or when it is no sign-in service.
5. Select **Connect yours** in the message, and [[#Connect your own account|connect your own account]] to try it.

| Service | Its address |
| --- | --- |
| Pocket ID | The address you open it at, such as `https://id.example.org` |
| Authelia | The address you open it at, such as `https://auth.example.org` |
| Keycloak | With the realm behind it: `https://keycloak.example.org/realms/home` |
| authentik | With the app behind it: `https://authentik.example.org/application/o/hatchdoor/` |

When you type an address that the service does not use for itself, Hatchdoor names the one it does.

You can also connect it in `.env`, with the variables in [[Settings and environment variables reference#The outside sign-in service]]. The page then shows them and cannot change them. A service that an admin connected in Settings before waits as long as `.env` names one, and counts again afterwards. When you take the service out of `.env` or put another address there, everybody who came in through it is signed out at the next start.

These are the two addresses, with the one you open Hatchdoor at in front. The page has both ready to copy:

| For | Address |
| --- | --- |
| Where people come back to | `https://notes.example.org/auth/callback` |
| Where the service tells Hatchdoor that someone signed out | `https://notes.example.org/auth/signed-out` |

## Pocket ID and a plain home address

If you open Hatchdoor at an address that starts with `http://`, such as `http://192.168.1.10:42824`, Pocket ID refuses to send people back there. You notice only when you sign in: Pocket ID saves the app without a warning, and Hatchdoor then says **Pocket ID doesn't accept sign-ins from this Hatchdoor's address yet**. Two ways out:

- **Give Hatchdoor an `https://` address**, with [[Install Hatchdoor with Docker Compose#Behind a reverse proxy|a reverse proxy]]. This is the better one.
- **Tell Pocket ID to allow it.** Set `ALLOW_INSECURE_CALLBACK_URLS=true` in Pocket ID's own environment and restart Pocket ID.

> [!warning] That setting covers every app on that Pocket ID
> There is no way to allow plain HTTP for Hatchdoor alone. With the setting on, Pocket ID sends people back to any app of yours over plain HTTP if that app asks for it, and somebody who listens on your network could take over such a sign-in.

Signing in with a password works at the plain address either way.

## Go straight to the service

If everybody here uses the service, Hatchdoor can skip its own sign-in page. Somebody who is signed in at the service already then opens Hatchdoor and types nothing.

Open **Settings** → **Security**, select the line of your service, and turn on **Go straight to Pocket ID**. Hatchdoor may ask for the code from your phone. In `.env` the switch is `HATCHDOOR_SIGN_IN_SERVICE_DIRECT=true`. No agent can turn it on or off.

The password box is still there, at `/sign-in` behind the address of your Hatchdoor, such as `https://notes.example.org/sign-in`. Tell the people who use a password. You need that address yourself on the day the service is down.

Signing out opens a page that says **You are signed out**, with a button for the service and one for a password. Without that page you would be signed in again at once. Hatchdoor also shows its own page when the service could not sign you in, or when a note you were writing is not saved yet.

## Choose the service on a setup or invite link

While a service is connected, a [[Install Hatchdoor with Docker Compose#Open the setup link|setup link]] and an [[How to add people and choose admins#Add a person|invite link]] ask **How do you want to sign in?** Whoever picks the service signs in there and comes back with their account connected. They choose no password, and after a passkey or a second step there they add no code either. After a weaker sign-in, Hatchdoor asks for a code from the phone as well, unless an admin [[How to add people and choose admins#Let people do without a code|lets that person do without one]].

A setup link asks this only when the service is in `.env`, because nobody can open Settings before the first admin is there.

Hatchdoor does not ask them whether to stay signed in, so this first sign-in ends when the browser closes or after a day without use. The next time, the tick is on the sign-in page. With the switch above on, it is at `/sign-in`.

## Connect your own account

Everybody who signs in with a password does this once for themselves. No admin can do it for them.

1. Open **Settings** → **Your sign-in and agent keys** → **How you sign in** and select **Connect** next to the name of the service.
2. Type the code from your phone and select **Go to Pocket ID**, or whatever the service is called.
3. Sign in there. You come straight back, and the line now names your account: *Pocket ID: nora*. Some services keep the name to themselves, and the line then says *connected*.

From then on, your password and that account both let you in. An account belongs to one person: one that somebody else here connected already is refused, and Hatchdoor then lets you pick another. The names do not matter. Hatchdoor goes by a number that the service gives each account and never changes, so two accounts with the same name or email address stay two accounts.

**Remove** on the same line takes the account off again, and signs out the other devices that came in through it. You can't remove your only way in.

## Live without a password

Once the service works for you, you can do without a password. On **How you sign in**, select **Remove** next to **Password**. That signs out your other devices that came in with it. Hatchdoor keeps the button back while the password is your only way in, and while your account waits for a service that is no longer connected.

**Choose one**, on the same line, gives you a password again. If you need a code from your phone and have none, you add it the first time you sign in with that password.

Some changes ask for [[The security model#Your own page|proof that it is you]]. If you have no password and no code, Hatchdoor sends you to the service to sign in once more, even when you are still signed in there. Then you have 15 minutes for changes like that. The trip leaves the page and brings you back to it, and you make the change then. A form that you open for such a change asks for the proof as it opens. If you had filled something in already, Hatchdoor says so before you go, because the form is empty when you come back.

If you have both and forgot the password, sign in with the service, open **How you sign in** and select **Change** next to **Password**. The page has a link to remove the old one, and then you choose a new one.

## When Hatchdoor still asks for a code

A service says with a short word how somebody signed in. When it says that they used a passkey, or a password and a second step, Hatchdoor asks for nothing more. With any other word, or none, it asks for [[The security model#The code from your phone|the code from the person's phone]], as it does after a password. A code that the service sent by email does not count, because whoever can read the mailbox has it too.

These words count as strong without any setting:

| Word | What it says | Where it is written down |
| --- | --- | --- |
| `phr` | A sign-in that a fake website cannot steal, such as a passkey | [OpenID Connect EAP ACR Values 1.0](https://openid.net/specs/openid-connect-eap-acr-values-1_0.html) |
| `phrh` | The same, with the key in a separate piece of hardware | The same document |
| `mfa` | More than one step | [RFC 8176](https://www.rfc-editor.org/rfc/rfc8176) |

What each service sends:

- **Pocket ID** says `phr` for a passkey, and `otp` for a code by email or a one-time link, which stays weak. There is nothing to set.
- **Authelia** says `mfa` when more than one step was used, as [its list of these words](https://www.authelia.com/reference/guides/authentication-method-references/) has it. There is nothing to set.
- **Keycloak** says nothing until you tell it to. In the sign-in flow, open the settings of the second step, such as the one-time code or the passkey, and give it the reference value `mfa`. Then give Hatchdoor's client the mapper **Authentication Method Reference (AMR)**. Keycloak's [Server Administration Guide](https://www.keycloak.org/docs/latest/server_admin/) describes both.
- **authentik** says `mfa` when somebody used a second device after their password. Its documentation does not list its words, so this comes from its source code. For a passkey on the first screen it says `user`, which on its own only means that somebody was there. If your authentik lets people in with a passkey and never with less, you can add `user` yourself.

To add a word, type it under **When Hatchdoor skips its own code** while you connect the service, or put it in `HATCHDOOR_SIGN_IN_SERVICE_STRONG_WORDS`. Add only a word that your service sends for nothing weaker than a passkey or a second step.

## What Hatchdoor takes from the service, and what it ignores

It takes six things:

- the number that stands for the account, to know whose it is;
- the account's name, to show next to **Pocket ID** on your own page. It changes nothing here, and is as fresh as the last sign-in through the service;
- the word for how somebody signed in;
- a code for that one sign-in, to know it again;
- when it said so, to tell that sign-in from a later one;
- the message that somebody signed out there. Hatchdoor checks that the service signed it, that it is meant for this Hatchdoor and that it has not run out. It ends sign-ins that were made through the service, and changes nothing else.

It ignores the rest. It does not ask for an email address or a picture. Groups, admins and sign-in names are kept in Hatchdoor, so making somebody an admin there does not make them one here.

## Remove people in Hatchdoor too

> [!warning] Removing somebody at the service does not remove them here
> They can no longer sign in through the service, and a service that [[#Sign out there, and you are signed out here|tells Hatchdoor about it]] signs them out here. But their password and their agent keys keep working. Remove them under **Settings** → **People and groups** as well: [[How to add people and choose admins#Remove someone]].

## Sign out there, and you are signed out here

When somebody signs out at the service, the service can tell Hatchdoor, and Hatchdoor ends that sign-in here at once. The service does the same when you switch somebody's account off there: every device where they came in through the service is then signed out here. A sign-in with a password goes on, and so do agent keys.

This works when two things are true:

- The service has the address that ends in `/auth/signed-out`, as in [[#Connect it]].
- The service itself can reach Hatchdoor at that address, and not only your browser. Inside Docker a name can lead somewhere else than on your computer.

To try it, sign in at the service itself first. Then sign in to Hatchdoor through it, sign out at the service, and go back to Hatchdoor. It asks you to sign in again.

Signing out there ends the sign-ins that began in that same browser. Somebody who signed in at Pocket ID for Hatchdoor alone is not signed in at Pocket ID afterwards, so there is nothing to sign out of there. That sign-in ends with **Sign out** here, or when their account is switched off there.

> [!note] A service that says nothing signs nobody out
> Without that message, somebody who signed in through the service stays in here until their sign-in ends, after 30 days at most. The same goes for a message that got lost: Pocket ID tries four times within ten seconds and then gives up. When a sign-in runs out at the service by itself, Pocket ID sends nothing either. Use **Sign out everywhere** on [[How to add people and choose admins#Sign someone out|the person's page]] when it has to be certain.

## Change or disconnect the service

Open **Settings** → **Security** and select the line of your service. A service that `.env` names is changed there instead.

**Change** opens the form you connected it with. Leave the client secret empty to keep the one you have. As long as the address stays the same, nobody is signed out and nobody connects anything again.

**Disconnect** takes the service away. Nobody can sign in through it from then on.

For Hatchdoor another address is another service. So a new address in the form does two things at once: it disconnects the old service and connects the new one, for which you type the client secret again. Everybody then connects their account once more.

Before you disconnect a service or change its address, Hatchdoor shows two things:

- **Who has no password.** The service is their only way in, so make each of them [[How to get back in when you are locked out#You forgot your password|a reset link]] afterwards. If you are one of them yourself, Hatchdoor stops you: choose a password first, on your own page.
- **Sign out the devices that came in through it.** This is ticked. You stay signed in on the device in front of you. Without the tick, the others stay in until their sign-in ends.

The accounts people connected are kept. They are marked **waiting** and open nothing, and they work again when you connect the service at the same address.

## Take somebody's account off

When an account at the service was taken over, or belongs to the wrong person, an admin can take it off here. Open the person in **Settings** → **People and groups**, and select **Remove** next to the name of the service. Hatchdoor asks for the code from your phone.

The person can no longer sign in with that account, and the browsers where they did are signed out at once. Their password and their agent keys keep working. If the account was their only way in, Hatchdoor says so first and then offers to make a reset link. They hear about it the next time they open Hatchdoor.

You take your own account off on [[#Connect your own account|your own page]]. An agent with an admin key can do this too, but never to an admin.

## When the service is down

Hatchdoor's own sign-in page then says that it can't reach the service. How you get in depends on what you have:

- **You have a password.** Use it. If Hatchdoor goes straight to the service, open `/sign-in` behind its address. In the first minutes your browser can still be sent to the service and find nothing there.
- **You only have the service.** Ask an admin for a [[How to get back in when you are locked out#You only sign in through a service, and it is down|reset link]]. It gives you a password, and your account at the service stays connected. Remove the password later, or keep it.
- **You are an admin and only have the service.** Ask another admin for a reset link, or use [[How to get back in when you are locked out#There is no admin to ask|the command on the server]].

If no admin has a password, **Security** says so. One admin with a password saves you the command.

If you take the service out of `.env` again, or name one at another address, the accounts people connected wait, as after [[#Change or disconnect the service|a change in Settings]]. Both sign out everybody who came in through the old one.

If something else goes wrong, see [[How to troubleshoot common problems#The sign-in service does not let you in]].
