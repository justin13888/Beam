/**
 * What an operator does at the identity provider, done over Pocket ID's API:
 * registers Beam, and has one user in the group Beam's admins are. Run by
 * scripts/install-test.sh before Beam starts, it prints the settings Beam's
 * `.env` takes from it.
 */
import { api } from "./idp";

const callback = `${process.env.BEAM_URL}/v1/auth/callback`;

const client = await api("oidc/clients", {
	name: "Beam",
	callbackURLs: [callback],
	logoutCallbackURLs: [],
	isPublic: false,
	pkceEnabled: true,
});
const { secret } = await api(`oidc/clients/${client.id}/secret`, {});
const group = await api("user-groups", {
	name: "beam-admin",
	friendlyName: "Beam admins",
});
await api("users", {
	username: "ada",
	email: "ada@example.com",
	emailVerified: true,
	firstName: "Ada",
	lastName: "Example",
	displayName: "Ada Example",
	userGroupIds: [group.id],
});

console.log(`BEAM_OIDC_CLIENT_ID=${client.id}\nBEAM_OIDC_CLIENT_SECRET=${secret}`);
