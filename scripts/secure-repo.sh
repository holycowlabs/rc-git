#!/usr/bin/env bash
# Reads or applies the GitHub settings the release pipeline relies on (docs/safety.md,
# "Release signing"). With --check it only reads and exits 1 on any setting that differs; with
# --apply it writes them, as the signed-in gh account, which must be a repository admin. Run
# --apply yourself: it changes who can publish rc-git.
#
#   scripts/secure-repo.sh --check [owner/repo]
#   scripts/secure-repo.sh --apply [owner/repo]
#
# The settings:
#   - ruleset "release tags: create"   only a repository admin may create a v* tag
#   - ruleset "release tags: frozen"   nobody may move or delete a v* tag, admins included
#   - immutable releases               a published release's assets and tag never change
#   - the "master" branch ruleset      active, with no bypass actors, applied to the default
#                                      branch only, and with the rules in MASTER_RULES: pull
#                                      requests only, no force push, no deletion, linear
#                                      history, required status checks
#                                      (checked only: what it requires is the maintainer's call)
#   - secret scanning and push protection, private vulnerability reporting
#   - workflow token read-only by default, and unable to approve pull requests
# and checks, without changing anything, that no Actions secret anywhere in the repository looks
# like an Apple key: signing happens on the maintainer's Mac, never on GitHub.
set -euo pipefail

usage() { echo "usage: secure-repo.sh --check|--apply [owner/repo]"; }
case "${1:-}" in
--check | --apply) mode="$1" ;;
*)
  usage >&2
  exit 2
  ;;
esac
repo="${2:-holycowlabs/rc-git}"
if ! [[ $repo =~ ^[A-Za-z0-9._-]+/[A-Za-z0-9._-]+$ ]]; then
  echo "error: '$repo' is not owner/repo" >&2
  exit 2
fi

# The repository role id GitHub gives Admin in ruleset bypass lists.
ADMIN_ROLE=5
CREATE_RULESET="release tags: create"
FROZEN_RULESET="release tags: frozen"
# The rules the master ruleset must hold; the master check below says why.
MASTER_RULES=(deletion non_fast_forward pull_request required_linear_history required_status_checks)

drift=0
report() {
  local name="$1" actual="$2" wanted="$3"
  if [ "$actual" = "$wanted" ]; then
    echo "ok     $name"
  else
    echo "DRIFT  $name: is '$actual', want '$wanted'"
    drift=$((drift + 1))
  fi
}

ruleset_id() {
  gh api "repos/$repo/rulesets" --paginate --jq ".[] | select(.name == \"$1\") | .id"
}

ruleset_body() {
  local name="$1" rules="$2" bypass="$3"
  cat <<EOF
{"name": "$name", "target": "tag", "enforcement": "active",
 "conditions": {"ref_name": {"include": ["refs/tags/v*"], "exclude": []}},
 "rules": $rules, "bypass_actors": $bypass}
EOF
}

put_ruleset() {
  local name="$1" body
  body="$(ruleset_body "$name" "$2" "$3")"
  local id
  id="$(ruleset_id "$name")"
  if [ -n "$id" ]; then
    gh api -X PUT "repos/$repo/rulesets/$id" --input - <<<"$body" >/dev/null
  else
    gh api -X POST "repos/$repo/rulesets" --input - <<<"$body" >/dev/null
  fi
}

check_ruleset() {
  local name="$1" wanted_rules="$2" wanted_bypass="$3" id
  id="$(ruleset_id "$name")"
  if [ -z "$id" ]; then
    report "ruleset '$name'" missing present
    return
  fi
  local summary
  summary="$(gh api "repos/$repo/rulesets/$id" --jq \
    '[.enforcement, (.conditions.ref_name.include | join(",")),
      ([.rules[].type] | sort | join(",")),
      ([.bypass_actors[] | "\(.actor_type):\(.actor_id):\(.bypass_mode)"] | sort | join(","))]
     | join(" ")')"
  report "ruleset '$name'" "$summary" "active refs/tags/v* $wanted_rules $wanted_bypass"
}

if [ "$mode" = --apply ]; then
  put_ruleset "$CREATE_RULESET" '[{"type": "creation"}]' \
    "[{\"actor_id\": $ADMIN_ROLE, \"actor_type\": \"RepositoryRole\", \"bypass_mode\": \"always\"}]"
  put_ruleset "$FROZEN_RULESET" \
    '[{"type": "update"}, {"type": "deletion"}, {"type": "non_fast_forward"}]' '[]'
  gh api -X PUT "repos/$repo/immutable-releases" >/dev/null
  gh api -X PATCH "repos/$repo" --input - >/dev/null <<'EOF'
{"security_and_analysis": {"secret_scanning": {"status": "enabled"},
 "secret_scanning_push_protection": {"status": "enabled"}}}
EOF
  gh api -X PUT "repos/$repo/private-vulnerability-reporting" >/dev/null
  gh api -X PUT "repos/$repo/actions/permissions/workflow" \
    -f default_workflow_permissions=read -F can_approve_pull_request_reviews=false >/dev/null
  echo "applied; reading back:"
fi

check_ruleset "$CREATE_RULESET" creation "RepositoryRole:$ADMIN_ROLE:always"
check_ruleset "$FROZEN_RULESET" "deletion,non_fast_forward,update" ""
report "immutable releases" "$(gh api "repos/$repo/immutable-releases" --jq .enabled)" true
# A release signs what master holds, so nobody, admins included, may land on master except
# through a pull request that passed CI, or rewrite its history.
# Prints the ruleset's enforcement, its bypass actor count, the refs it applies to and the
# MASTER_RULES it lacks; prints nothing when GitHub cannot be read, which report counts as drift.
master_state() {
  local answer enforcement bypass target include exclude types rule missing=""
  answer="$(gh api "repos/$repo/rulesets/$1" --jq \
    'def refs: . // [] | join(",") | if . == "" then "none" else . end;
     [.enforcement, (.bypass_actors | length | tostring), .target,
      (.conditions.ref_name.include | refs), (.conditions.ref_name.exclude | refs),
      ",\([.rules[].type] | join(",")),"] | join(" ")')" || return 1
  read -r enforcement bypass target include exclude types <<<"$answer"
  for rule in "${MASTER_RULES[@]}"; do
    [[ $types == *",$rule,"* ]] || missing+="${missing:+,}$rule"
  done
  echo "$enforcement, $bypass bypass actors, $target $include excluding $exclude," \
    "missing rules: ${missing:-none}"
}
# The ruleset names ~DEFAULT_BRANCH while the release scripts name master, so the two must agree.
report "default branch" "$(gh api "repos/$repo" --jq .default_branch)" master
master_id="$(ruleset_id master)"
if [ -n "$master_id" ]; then
  report "ruleset 'master' (enforcement, bypass actors, refs, rules)" \
    "$(master_state "$master_id")" \
    "active, 0 bypass actors, branch ~DEFAULT_BRANCH excluding none, missing rules: none"
else
  report "ruleset 'master'" missing present
fi
# Signing keys stay off GitHub: any Actions secret, repository- or environment-level, whose
# name looks like an Apple credential is drift. A listing that fails is drift too, never "none".
secret_names() {
  gh api "repos/$repo/actions/secrets" --paginate --jq '.secrets[].name' || return 1
  local environments environment
  environments="$(gh api "repos/$repo/environments" --jq '.environments[].name')" || return 1
  for environment in $environments; do
    gh api "repos/$repo/environments/$environment/secrets" --paginate \
      --jq ".secrets[].name | \"$environment/\" + ." || return 1
  done
}
if names="$(secret_names)"; then
  apple_secrets="$(grep -iE 'apple|developer|notar|p12|p8|cert|sign' <<<"$names" |
    LC_ALL=C sort | paste -sd ' ' -)" || apple_secrets=""
  report "Apple keys stored on GitHub" "${apple_secrets:-none}" none
else
  report "Apple keys stored on GitHub" "unreadable (need admin access)" none
fi
report "secret scanning" \
  "$(gh api "repos/$repo" --jq .security_and_analysis.secret_scanning.status)" enabled
report "secret scanning push protection" \
  "$(gh api "repos/$repo" --jq .security_and_analysis.secret_scanning_push_protection.status)" enabled
report "private vulnerability reporting" \
  "$(gh api "repos/$repo/private-vulnerability-reporting" --jq .enabled)" true
report "default workflow token" \
  "$(gh api "repos/$repo/actions/permissions/workflow" --jq \
    '"\(.default_workflow_permissions) approve=\(.can_approve_pull_request_reviews)"')" \
  "read approve=false"

if [ "$drift" -gt 0 ]; then
  echo "$drift setting(s) differ; run scripts/secure-repo.sh --apply as a repository admin" >&2
  exit 1
fi
