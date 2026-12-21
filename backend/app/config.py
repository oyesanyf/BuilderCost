from __future__ import annotations

import os
from functools import lru_cache
from pathlib import Path
from pydantic_settings import BaseSettings, SettingsConfigDict


BACKEND_DIR = Path(__file__).resolve().parents[1]
WORKSPACE_DIR = BACKEND_DIR.parent


class Settings(BaseSettings):
    model_config = SettingsConfigDict(
        env_file=str(BACKEND_DIR / ".env"),
        env_file_encoding="utf-8",
        extra="ignore",
    )

    # Local Ollama defaults
    ollama_base_url: str = "http://127.0.0.1:11434"
    ollama_default_vision_model: str = "moondream:latest"
    ollama_default_reasoning_model: str = "qwen2.5:7b"
    ollama_default_search_model: str = "qwen2.5:7b"
    ollama_timeout_seconds: float = 360.0

    # Optional Paid AI Providers — MUST remain strictly blank ("") by default
    paid_ai_provider: str = ""
    gemini_api_key: str = ""
    gemini_model: str = ""
    gemini_base_url: str = ""
    openai_api_key: str = ""
    openai_model: str = ""
    openai_base_url: str = ""
    anthropic_api_key: str = ""
    anthropic_model: str = ""
    anthropic_base_url: str = ""

    # Lean 4 Validator paths
    lean_validator_exe: str = ""
    lean_project_dir: str = ""

    # Continuous RL Memory & Application SQLite Persistence
    rl_db_path: str = ""
    app_db_path: str = ""
    enable_continuous_rl: bool = True

    # Geocoding, FX & Live Pricing (all optional keys strictly blank by default)
    nominatim_user_agent: str = "BuilderCostEstimator/1.0"
    # 100% Free APIs (high daily/monthly quotas)
    bls_api_key: str = ""
    fred_api_key: str = ""
    census_api_key: str = ""
    google_cse_api_key: str = ""
    google_cse_cx: str = ""
    geoapify_api_key: str = ""
    opencage_api_key: str = ""
    exchangerate_api_key: str = ""
    # Free-Tier / Paid Retailer & Construction Cost APIs
    serpapi_api_key: str = ""
    serper_api_key: str = ""
    brave_search_api_key: str = ""
    tavily_api_key: str = ""
    exa_api_key: str = ""
    onebuild_api_key: str = ""
    cors_origins: str = "http://127.0.0.1:3000,http://localhost:3000"

    def resolved_lean_project_dir(self) -> Path:
        if self.lean_project_dir.strip():
            return Path(self.lean_project_dir.strip())
        return WORKSPACE_DIR / "lean_validator"

    def resolved_lean_exe(self) -> Path:
        if self.lean_validator_exe.strip():
            return Path(self.lean_validator_exe.strip())
        exe_name = "buildercost_validator.exe" if os.name == "nt" else "buildercost_validator"
        return self.resolved_lean_project_dir() / ".lake" / "build" / "bin" / exe_name

    def resolved_elan_bin(self) -> Path:
        user_profile = os.environ.get("USERPROFILE")
        if user_profile:
            return Path(user_profile) / ".elan" / "bin"
        return Path.home() / ".elan" / "bin"

    def resolved_data_dir(self) -> Path:
        override = os.environ.get("BUILDERCOST_DATA_DIR", "").strip()
        if override:
            return Path(override)
        return BACKEND_DIR / "data"

    def resolved_rl_db_path(self) -> Path:
        if self.rl_db_path.strip():
            return Path(self.rl_db_path.strip())
        return self.resolved_data_dir() / "rl_memory.db"

    def resolved_app_db_path(self) -> Path:
        if self.app_db_path.strip():
            return Path(self.app_db_path.strip())
        return self.resolved_data_dir() / "buildercost.db"

    def cors_origin_list(self) -> list[str]:
        return [o.strip() for o in self.cors_origins.split(",") if o.strip()]

    def paid_provider_public_status(self) -> dict[str, dict[str, object]]:
        """Return public paid-provider status without ever exposing secrets."""
        return {
            "gemini": {
                "enabled": bool(self.gemini_api_key.strip()),
                "api_key_configured": bool(self.gemini_api_key.strip()),
                "model": self.gemini_model.strip(),
                "base_url": self.gemini_base_url.strip(),
            },
            "openai": {
                "enabled": bool(self.openai_api_key.strip()),
                "api_key_configured": bool(self.openai_api_key.strip()),
                "model": self.openai_model.strip(),
                "base_url": self.openai_base_url.strip(),
            },
            "anthropic": {
                "enabled": bool(self.anthropic_api_key.strip()),
                "api_key_configured": bool(self.anthropic_api_key.strip()),
                "model": self.anthropic_model.strip(),
                "base_url": self.anthropic_base_url.strip(),
            },
        }

    def pricing_api_public_status(self) -> dict[str, dict[str, object]]:
        """Return public boolean status for optional pricing/search APIs without exposing secrets."""
        return {
            "serpapi": {
                "configured": bool(self.serpapi_api_key.strip()),
                "label": "SerpApi (Home Depot & Google Shopping)",
                "tier": "Paid / 100 free/mo",
                "signup_url": "https://serpapi.com/",
            },
            "serper": {
                "configured": bool(self.serper_api_key.strip()),
                "label": "Serper.dev (Google Search & Shopping)",
                "tier": "Paid / 2,500 free credits",
                "signup_url": "https://serper.dev/",
            },
            "brave_search": {
                "configured": bool(self.brave_search_api_key.strip()),
                "label": "Brave Web Search API",
                "tier": "Paid / Free tier available",
                "signup_url": "https://api.search.brave.com/",
            },
            "tavily": {
                "configured": bool(self.tavily_api_key.strip()),
                "label": "Tavily AI Search API",
                "tier": "Paid / 1,000 free/mo",
                "signup_url": "https://tavily.com/",
            },
            "exa": {
                "configured": bool(self.exa_api_key.strip()),
                "label": "Exa Semantic Search API",
                "tier": "Paid / Free credits",
                "signup_url": "https://exa.ai/",
            },
            "bls": {
                "configured": bool(self.bls_api_key.strip()),
                "label": "US BLS Public API v2 (Wages & PPI)",
                "tier": "100% Free (500 req/day)",
                "signup_url": "https://data.bls.gov/registrationEngine/",
            },
            "fred": {
                "configured": bool(self.fred_api_key.strip()),
                "label": "FRED Economic Data API (Wages & PPI)",
                "tier": "100% Free (120 req/min)",
                "signup_url": "https://fred.stlouisfed.org/docs/api/api_key.html",
            },
            "census": {
                "configured": bool(self.census_api_key.strip()),
                "label": "US Census Bureau Construction API",
                "tier": "100% Free (Unlimited)",
                "signup_url": "https://api.census.gov/data/key_signup.html",
            },
            "google_cse": {
                "configured": bool(self.google_cse_api_key.strip() and self.google_cse_cx.strip()),
                "label": "Google Programmable Search JSON",
                "tier": "Free (100 req/day)",
                "signup_url": "https://programmablesearchengine.google.com/",
            },
            "geoapify": {
                "configured": bool(self.geoapify_api_key.strip()),
                "label": "Geoapify Global Geocoding API",
                "tier": "Free (3,000 req/day)",
                "signup_url": "https://www.geoapify.com/",
            },
            "opencage": {
                "configured": bool(self.opencage_api_key.strip()),
                "label": "OpenCage Global Geocoding API",
                "tier": "Free (2,500 req/day)",
                "signup_url": "https://opencagedata.com/api",
            },
            "exchangerate": {
                "configured": bool(self.exchangerate_api_key.strip()),
                "label": "ExchangeRate-API Live FX",
                "tier": "Free (1,500 req/mo)",
                "signup_url": "https://www.exchangerate-api.com/",
            },
            "onebuild": {
                "configured": bool(self.onebuild_api_key.strip()),
                "label": "1Build Construction Cost API",
                "tier": "Commercial Construction API",
                "signup_url": "https://www.1build.com/api",
            },
        }


@lru_cache(maxsize=1)
def get_settings() -> Settings:
    return Settings()
