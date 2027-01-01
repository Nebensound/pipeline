# The organization's secrets

Secrets the pipeline reads, kept as secrets of the organization, so that they
stand in one place for every repository that needs them. Only the owner of the
organization creates them; no file, issue, pull request or log ever holds one.

| Secret                | Read by                                 | Open to                                                       |
| --------------------- | --------------------------------------- | ------------------------------------------------------------- |
| `RELEASE_SIGNING_KEY` | the step `Release` of the job `Publish` | the repositories with a [signed build](../register.md#builds) |

## The key that signs release assets

The release stage signs every asset of a signed build with this key (see
[Signed release assets](../calling.md#signed-release-assets)). It is one Ed25519
private key in the PEM form of PKCS#8. The pipeline has no other copy of it.

Who holds the key can make a package every device takes. Open the secret to
the repositories that release signed assets and to no other: a person who may
push a branch to a repository can name its secrets in a workflow of that
branch (see [the trust model](../principles.md#the-trust-model-today)).

### The public key

No key is in use yet. The change that puts one in use states its public key
here, in Base64, the form a device is given it in.

### Creating the key

With OpenSSL 3; the `openssl` macOS brings along is LibreSSL, so there it is the
one of Homebrew, `$(brew --prefix openssl@3)/bin/openssl`. `gh` needs a token
with the scope `admin:org`.

```sh
umask 077
openssl genpkey -algorithm ed25519 -out release-signing-key.pem

# The public key, which is no secret: 32 bytes in Base64.
openssl pkey -in release-signing-key.pem -pubout -outform DER | tail -c 32 | base64

gh secret set RELEASE_SIGNING_KEY --org Nebensound --repos "<repository>,<repository>" \
  < release-signing-key.pem
```

GitHub never shows a secret again. Keep the file in the organization's password
manager, and delete it from the computer after that. Without a copy, a lost
secret means a new key on every device.

What the organization holds, without the key itself:

```sh
gh api orgs/Nebensound/actions/secrets/RELEASE_SIGNING_KEY --jq .visibility
# expected: selected
gh api orgs/Nebensound/actions/secrets/RELEASE_SIGNING_KEY/repositories --jq '.repositories[].name'
```
