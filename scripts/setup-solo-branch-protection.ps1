<#
.SYNOPSIS
    Configures Solo-Developer GitHub Repository Security & Main Branch Protection
    for oyesanyf/BuilderCost.
.DESCRIPTION
    - Ensures only the solo repository owner (@oyesanyf) can bypass/push to main
    - Blocks force pushes and branch deletions
    - Requires linear history and passing RAPTOR Security Scans, CodeQL, and Lean 4 CI checks
    - Sets required_approving_review_count = 0 so a solo developer is never deadlocked on self-PRs
    - Enables GitHub Vulnerability Alerts & Automated Security Fixes
.EXAMPLE
    .\scripts\setup-solo-branch-protection.ps1
#>
param(
    [string]$Repo = 'oyesanyf/BuilderCost',
    [string]$Branch = 'main'
)

$ErrorActionPreference = 'Stop'

$gh = Get-Command gh -ErrorAction SilentlyContinue
if (-not $gh) {
    Write-Host 'GitHub CLI (gh) is not installed on PATH.' -ForegroundColor Yellow
    Write-Host 'Install via: winget install --id GitHub.cli -e' -ForegroundColor Cyan
    Write-Host 'Then sign in: gh auth login' -ForegroundColor Cyan
    Write-Host 'Or import .github/rulesets/main-solo-dev.json directly in GitHub -> Settings -> Rules -> Rulesets -> Import a ruleset.' -ForegroundColor Green
    exit 1
}

Write-Host "[BuilderCost] Verifying GitHub CLI authentication for $Repo..." -ForegroundColor Cyan
& gh auth status
if ($LASTEXITCODE -ne 0) {
    throw 'Run "gh auth login" first to authenticate as @oyesanyf.'
}

# 1. Enable Dependabot vulnerability alerts & automated security fixes
Write-Host '[BuilderCost] Enabling Dependabot vulnerability alerts and automated security fixes...' -ForegroundColor Cyan
& gh api -X PUT "repos/$Repo/vulnerability-alerts" 2>$null
& gh api -X PUT "repos/$Repo/automated-security-fixes" 2>$null

# 2. Apply Solo-Developer Ruleset from .github/rulesets/main-solo-dev.json (blocks force-push/delete, enforces RAPTOR + CodeQL + Lean 4 CI, Admin-only bypass)
$rulesetPath = Join-Path $PSScriptRoot '..\.github\rulesets\main-solo-dev.json'
if (-not (Test-Path $rulesetPath)) {
    throw "Ruleset file not found: $rulesetPath"
}

Write-Host "[BuilderCost] Applying Solo-Developer Ruleset to $Repo ($Branch)..." -ForegroundColor Cyan
& gh api -X POST "repos/$Repo/rulesets" --input $rulesetPath
if ($LASTEXITCODE -ne 0) {
    Write-Warning 'Ruleset API call returned non-zero (Free private repos require public visibility or GitHub Pro for rulesets; trying classic branch protection fallback...).'
    $classicBody = @'
{
  "required_status_checks": {
    "strict": true,
    "contexts": [
      "RAPTOR Security Scan (Semgrep, Bandit, Gitleaks, SCA)",
      "CodeQL SAST (python)",
      "CodeQL SAST (javascript-typescript)",
      "Lean 4 Formal Verification & Backend Security Tests"
    ]
  },
  "enforce_admins": false,
  "required_pull_request_reviews": null,
  "restrictions": null,
  "required_linear_history": true,
  "allow_force_pushes": false,
  "allow_deletions": false
}
'@
    $classicBody | & gh api -X PUT "repos/$Repo/branches/$Branch/protection" --input -
    if ($LASTEXITCODE -ne 0) {
        throw 'Branch protection API failed. Verify repository visibility/plan or import .github/rulesets/main-solo-dev.json in GitHub Settings -> Rules.'
    }
}

Write-Host "[BuilderCost] Solo-developer branch protection & RAPTOR security gates configured on $Repo ($Branch)!" -ForegroundColor Green
