const encoder = new TextEncoder();

function base64url(bytes) {
  return btoa(String.fromCharCode(...bytes)).replaceAll("+", "-").replaceAll("/", "_").replace(/=+$/, "");
}

function unbase64url(value) {
  if (!/^[A-Za-z0-9_-]+$/.test(value)) throw new Error("Invalid base64url");
  return Uint8Array.from(atob(value.replaceAll("-", "+").replaceAll("_", "/")), c => c.charCodeAt(0));
}

export const randomId = () => base64url(crypto.getRandomValues(new Uint8Array(32)));
export const isChallenge = value => typeof value === "string" && /^[A-Za-z0-9_-]{42}[AEIMQUYcgkosw048]$/.test(value);
export const isVerifier = value => typeof value === "string" && /^[A-Za-z0-9._~-]{43,128}$/.test(value);

export async function s256(verifier) {
  return base64url(new Uint8Array(await crypto.subtle.digest("SHA-256", encoder.encode(verifier))));
}

export async function verifyChallenge(verifier, expected) {
  if (!isVerifier(verifier) || !isChallenge(expected)) return false;
  const actual = await s256(verifier);
  let difference = 0;
  for (let i = 0; i < actual.length; i++) difference |= actual.charCodeAt(i) ^ expected.charCodeAt(i);
  return difference === 0;
}

async function importKey(secret) {
  if (!isChallenge(secret)) throw new Error("Invalid session encryption key");
  return crypto.subtle.importKey("raw", unbase64url(secret), "AES-GCM", false, ["encrypt", "decrypt"]);
}

export async function encrypt(secret, id, value) {
  const iv = crypto.getRandomValues(new Uint8Array(12));
  const ciphertext = await crypto.subtle.encrypt(
    { name: "AES-GCM", iv, additionalData: encoder.encode(id) },
    await importKey(secret), encoder.encode(JSON.stringify(value))
  );
  return base64url(iv) + "." + base64url(new Uint8Array(ciphertext));
}

export async function decrypt(secret, id, blob) {
  const [iv, ciphertext] = blob.split(".");
  const plaintext = await crypto.subtle.decrypt(
    { name: "AES-GCM", iv: unbase64url(iv), additionalData: encoder.encode(id) },
    await importKey(secret), unbase64url(ciphertext)
  );
  return JSON.parse(new TextDecoder().decode(plaintext));
}
