import { RAW_MEDIA } from "./github.mjs";

export const VAULT_PREFIX = "/api/github/vault/";
const repoName = /^[A-Za-z0-9_.-]{1,100}$/;
export const validRepoName = name => typeof name === "string" && repoName.test(name) && name !== "." && name !== "..";
export function validSlug(slug) {
  if (typeof slug !== "string") return false;
  const [owner, name, extra] = slug.split("/");
  return extra === undefined && /^[A-Za-z0-9][A-Za-z0-9-]{0,38}$/.test(owner) && validRepoName(name);
}

export function validBranch(branch) {
  return typeof branch === "string" && branch.length <= 255 && branch !== "@" &&
    !branch.startsWith("-") && !branch.endsWith(".") &&
    !/[\x00-\x20\x7f~^:?*\[\\]|\.\.|@\{|%[0-9a-f]{2}/i.test(branch) &&
    branch.split("/").every(part => part && !part.startsWith(".") && !part.endsWith(".lock"));
}

const safeSegment = part => part && part !== "." && part !== ".." && !/[/\\\x00-\x1f\x7f]|%[0-9a-f]{2}/i.test(part);
const isObjectId = value => typeof value === "string" && /^[a-f0-9]{40}$/i.test(value);
const gitObjects = new Set(["blobs", "trees", "commits"]);

export function pagination(params) {
  if ([...params.keys()].some(key => key !== "page" && key !== "per_page")) return null;
  function integer(key, fallback, max) {
    const values = params.getAll(key);
    if (!values.length) return fallback;
    const n = Number(values[0]);
    return values.length === 1 && /^[1-9]\d*$/.test(values[0]) && n <= max ? n : null;
  }
  const page = integer("page", 1, Number.MAX_SAFE_INTEGER);
  const perPage = integer("per_page", 100, 100);
  return page && perPage ? { page, perPage } : null;
}

export function vaultOperation(url, request, session) {
  if (!session.bound_repo) return null;
  let parts;
  try {
    parts = url.pathname.slice(VAULT_PREFIX.length).split("/").map(decodeURIComponent);
  } catch {
    return null;
  }
  const [repos, owner, repo, ...rest] = parts;
  if (repos !== "repos" || !validSlug(owner + "/" + repo) ||
      (owner + "/" + repo).toLowerCase() !== session.bound_repo.toLowerCase()) return null;

  const { method } = request;
  const [area, endpoint, kind, ...tail] = rest;
  const get = method === "GET";
  let allowed = false;
  let encode = rest;
  let queryKeys = [];
  let raw = false;
  let mutation;
  if (!rest.length && get) {
    allowed = true;
  } else if (area === "git") {
    if (gitObjects.has(endpoint)) {
      allowed = (get && rest.length === 3 && isObjectId(kind)) || (method === "POST" && rest.length === 2);
      if (get && endpoint === "trees") queryKeys = ["recursive"];
    } else if (kind === "heads" && ((get && endpoint === "ref") || (method === "PATCH" && endpoint === "refs"))) {
      const branch = tail.join("/");
      allowed = validBranch(branch);
      encode = [area, endpoint, kind, ...branch.split("/")];
      if (!get) mutation = "update_ref";
    } else if (method === "POST" && endpoint === "refs" && rest.length === 2) {
      allowed = true;
      mutation = "create_ref";
    }
  } else if (area === "commits" && rest.length === 1 && get) {
    allowed = true;
    queryKeys = ["path", "sha", "per_page"];
  } else if (area === "contents" && rest.length > 1 && rest.slice(1).every(safeSegment)) {
    if (get) {
      allowed = true;
      queryKeys = ["ref"];
      raw = request.headers.get("Accept") === RAW_MEDIA;
    } else if (method === "PUT" && rest.join("/") === "contents/.app/.keep") {
      allowed = true;
      mutation = "initialize";
    }
  }
  if (!allowed) return null;

  const params = new URLSearchParams();
  for (const [key, value] of url.searchParams) {
    if (!queryKeys.includes(key) || params.has(key) || !value || /[\x00-\x1f\x7f]/.test(value)) return null;
    if (key === "recursive" && value !== "1") return null;
    if (key === "per_page" && !pagination(new URLSearchParams({ per_page: value }))) return null;
    params.set(key, value);
  }
  const path = "/repos/" + session.bound_repo + (encode.length ? "/" + encode.map(encodeURIComponent).join("/") : "");
  return { path: path + (params.size ? "?" + params : ""), raw, mutation };
}

export function vaultMutation(operation, body) {
  switch (operation) {
    case "update_ref":
      return isObjectId(body.sha) && (body.force === undefined || body.force === false) ?
        { sha: body.sha, force: false } : null;
    case "create_ref":
      return isObjectId(body.sha) && typeof body.ref === "string" && body.ref.startsWith("refs/heads/") &&
        validBranch(body.ref.slice("refs/heads/".length)) ? { ref: body.ref, sha: body.sha } : null;
    case "initialize":
      return typeof body.message === "string" && typeof body.content === "string" &&
        (body.branch === undefined || validBranch(body.branch)) && body.sha === undefined ?
        { message: body.message, content: body.content, branch: body.branch } : null;
  }
}
