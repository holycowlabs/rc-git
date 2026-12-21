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
#   - environment "release"            deploys only from v* tags, after a required reviewer
#   - environment "notary-audit"       deploys only from master, for the weekly notary audit
#   - secret scanning and push protection, private vulnerability reporting
#   - workflow token read-only by default, and unable to approve pull requests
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

policies() {
  gh api "repos/$repo/environments/$1/deployment-branch-policies" \
    --jq '[.branch_policies[] | "\(.type):\(.name)"] | sort | join(",")'
}

add_policy() {
  local environment="$1" type="$2" name="$3"
  if [[ ",$(policies "$environment")," != *",$type:$name,"* ]]; then
    gh api -X POST "repos/$repo/environments/$environment/deployment-branch-policies" \
      -f name="$name" -f type="$type" >/dev/null
  fi
}

if [ "$mode" = --apply ]; then
  reviewer="$(gh api user --jq .id)"
  put_ruleset "$CREATE_RULESET" '[{"type": "creation"}]' \
    "[{\"actor_id\": $ADMIN_ROLE, \"actor_type\": \"RepositoryRole\", \"bypass_mode\": \"always\"}]"
  put_ruleset "$FROZEN_RULESET" \
    '[{"type": "update"}, {"type": "deletion"}, {"type": "non_fast_forward"}]' '[]'
  gh api -X PUT "repos/$repo/immutable-releases" >/dev/null
  gh api -X PUT "repos/$repo/environments/release" --input - >/dev/null <<EOF
{"reviewers": [{"type": "User", "id": $reviewer}], "prevent_self_review": false,
 "deployment_branch_policy": {"protected_branches": false, "custom_branch_policies": true}}
EOF
  add_policy release tag 'v*'
  gh api -X PUT "repos/$repo/environments/notary-audit" --input - >/dev/null <<'EOF'
{"deployment_branch_policy": {"protected_branches": false, "custom_branch_policies": true}}
EOF
  add_policy notary-audit branch master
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
if gh api "repos/$repo/environments/release" >/dev/null 2>&1; then
  report "environment 'release' reviewers" \
    "$(gh api "repos/$repo/environments/release" --jq \
      '[.protection_rules[] | select(.type == "required_reviewers") | .reviewers[].reviewer.login]
       | length > 0')" true
  report "environment 'release' deploys from" "$(policies release)" "tag:v*"
else
  report "environment 'release'" missing present
fi
if gh api "repos/$repo/environments/notary-audit" >/dev/null 2>&1; then
  report "environment 'notary-audit' deploys from" "$(policies notary-audit)" "branch:master"
else
  report "environment 'notary-audit'" missing present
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
