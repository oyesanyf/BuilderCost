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

    # Continuous RL Memory (SQLite trajectory & online policy calibration store)
    rl_db_path: str = ""
    enable_continuous_rl: bool = True

    # Geocoding & Live Pricing (optional search API keys strictly blank by default)
    nominatim_user_agent: str = "BuilderCostEstimator/1.0"
    bls_api_key: str = ""
    brave_search_api_key: str = ""
    serper_api_key: str = ""
    tavily_api_key: str = ""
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

    def resolved_rl_db_path(self) -> Path:
        if self.rl_db_path.strip():
            return Path(self.rl_db_path.strip())
        return BACKEND_DIR / "data" / "rl_memory.db"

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


@lru_cache(maxsize=1)
def get_settings() -> Settings:
    return Settings()
