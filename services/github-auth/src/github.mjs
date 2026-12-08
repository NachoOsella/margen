const JSON_MEDIA = "application/vnd.github+json";
export const RAW_MEDIA = "application/vnd.github.raw+json";

export class GitHubError extends Error {
  constructor(code = "github_unavailable") {
    super(code);
    this.code = code;
  }
}

export const isToken = value => typeof value === "string" && /^[!-~]{1,2048}$/.test(value);
const lifetime = value => Number.isSafeInteger(value) && value > 0 ? value : null;

function base(value) {
  const url = new URL(value);
  if (url.protocol !== "https:" || url.username || url.password || url.search || url.hash) {
    throw new GitHubError();
  }
  return url.href.replace(/\/$/, "");
}

export function github(env, fetch) {
  const apiBase = base(env.GITHUB_API_BASE ?? "https://api.github.com");
  const oauthBase = base(env.GITHUB_OAUTH_BASE ?? "https://github.com");
  const clientId = env.GITHUB_CLIENT_ID;
  const clientSecret = env.GITHUB_CLIENT_SECRET;
  if (!isToken(clientId) || !isToken(clientSecret)) throw new GitHubError();

  const send = (url, options) => fetch(url, {
    ...options, redirect: "manual", signal: AbortSignal.timeout(12_000)
  });

  async function tokens(fields) {
    const response = await send(oauthBase + "/login/oauth/access_token", {
      method: "POST",
      headers: { Accept: "application/json", "Content-Type": "application/x-www-form-urlencoded" },
      body: new URLSearchParams({ client_id: clientId, client_secret: clientSecret, ...fields })
    });
    if (response.status !== 200 && response.status !== 400 && response.status !== 401) throw new GitHubError();
    const data = await response.json();
    if (data?.error === "invalid_grant" || data?.error === "bad_refresh_token") {
      throw new GitHubError("invalid_grant");
    }
    if (!response.ok || data?.error || !isToken(data?.access_token) ||
        (data.refresh_token != null && !isToken(data.refresh_token))) throw new GitHubError();
    return {
      access_token: data.access_token,
      refresh_token: data.refresh_token ?? null,
      expires_in: lifetime(data.expires_in),
      refresh_token_expires_in: lifetime(data.refresh_token_expires_in),
      scope: typeof data.scope === "string" ? data.scope : ""
    };
  }

  function api(path, token, { method = "GET", body, etag, raw = false } = {}) {
    const headers = {
      Accept: raw ? RAW_MEDIA : JSON_MEDIA,
      Authorization: "Bearer " + token,
      "User-Agent": "margen-github-auth",
      "X-GitHub-Api-Version": "2022-11-28"
    };
    if (body !== undefined) headers["Content-Type"] = "application/json";
    if (etag !== null && etag !== undefined) headers["If-None-Match"] = etag;
    return send(apiBase + path, { method, headers, body });
  }

  return {
    authorize(redirectUri, state, challenge) {
      const params = new URLSearchParams({
        client_id: clientId, redirect_uri: redirectUri, scope: "repo offline_access",
        state, code_challenge: challenge, code_challenge_method: "S256"
      });
      return oauthBase + "/login/oauth/authorize?" + params;
    },
    exchange: (code, verifier, redirectUri) => tokens({
      code, code_verifier: verifier, redirect_uri: redirectUri
    }),
    refresh: refreshToken => tokens({ grant_type: "refresh_token", refresh_token: refreshToken }),
    async revoke(accessToken) {
      const response = await send(apiBase + "/applications/" + encodeURIComponent(clientId) + "/grant", {
        method: "DELETE",
        headers: {
          Authorization: "Basic " + btoa(clientId + ":" + clientSecret),
          Accept: JSON_MEDIA,
          "Content-Type": "application/json",
          "User-Agent": "margen-github-auth",
          "X-GitHub-Api-Version": "2022-11-28"
        },
        body: JSON.stringify({ access_token: accessToken })
      });
      if (response.status !== 204 && response.status !== 404) throw new GitHubError();
    },
    async user(token) {
      const response = await api("/user", token);
      if (!response.ok) throw new GitHubError();
      const { id, login, name } = await response.json();
      if (!Number.isSafeInteger(id) || id < 1 || typeof login !== "string" || !login) throw new GitHubError();
      return { id, login, name: typeof name === "string" ? name : null };
    },
    listRepos: (token, page, perPage) => api("/user/repos?" + new URLSearchParams({
      affiliation: "owner,collaborator,organization_member", sort: "updated", per_page: perPage, page
    }), token),
    createRepo: (token, name, description) => api("/user/repos", token, {
      method: "POST", body: JSON.stringify({ name, description, private: true })
    }),
    api
  };
}

const knownMessages = ["Git Repository is empty.", "Update is not a fast forward", "Reference already exists"];

function repoItem(repo) {
  return {
    ...repo,
    disabled: repo.disabled === true,
    can_push: repo.permissions?.push === true
  };
}

export async function forwarded(response, { raw = false, pagination = false, repositoryList = false, repositoryCreated = false } = {}) {
  const headers = new Headers({ "Content-Type": raw && response.ok ? "application/octet-stream" : "application/json" });
  for (const [name, value] of response.headers) {
    if (name.startsWith("x-ratelimit-") || name === "etag" || name === "retry-after" ||
        (pagination && name === "link")) headers.set(name, value);
  }
  const { status } = response;
  if (status === 304 || status === 204 || status === 205) return new Response(null, { status, headers });
  if (response.ok) {
    if (repositoryList) {
      const repos = await response.json();
      if (!Array.isArray(repos)) throw new GitHubError();
      return new Response(JSON.stringify(repos.filter(repo =>
        repo?.private === true && repo.archived !== true && repo.disabled !== true).map(repoItem)), { status, headers });
    }
    if (repositoryCreated) return new Response(JSON.stringify(repoItem(await response.json())), { status, headers });
    return new Response(response.body, { status, headers });
  }
  // Keep only fixed messages that the sync client uses to classify Git data failures.
  let message;
  let code = status === 403 && response.headers.has("X-GitHub-SSO") ? "org_restricted" : "github_request_failed";
  if (status === 409 || status === 422) {
    const body = await response.json().catch(() => null);
    message = knownMessages.find(text => typeof body?.message === "string" && body.message.includes(text));
    if (repositoryCreated && Array.isArray(body?.errors) && body.errors.some(item =>
      item?.field === "name" && (item.code === "already_exists" || item.message === "name already exists on this account"))) {
      code = "repo_already_exists";
    }
  } else {
    await response.body?.cancel();
  }
  return new Response(JSON.stringify({ error: code, message }), {
    status: status >= 400 ? status : 502, headers
  });
}
