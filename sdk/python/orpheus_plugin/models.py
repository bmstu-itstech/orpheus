"""Data structures and constants for the Orpheus plugin protocol."""

from dataclasses import dataclass, field
from enum import Enum
from typing import Any, Dict, List, Optional


class CueState(str, Enum):
    FINISHED = "finished"
    RUNNING = "running"
    FAILED = "failed"


class LogLevel(str, Enum):
    DEBUG = "debug"
    INFO = "info"
    WARN = "warn"
    ERROR = "error"


@dataclass
class InitializeParams:
    plugin_version: str
    api_version: str
    granted: List[str] = field(default_factory=list)
    settings: Dict[str, Any] = field(default_factory=dict)


@dataclass
class CueStartParams:
    cue_id: str
    kind: str
    params: Dict[str, Any] = field(default_factory=dict)
    at_us: Optional[int] = None


@dataclass
class CueActionParams:
    cue_id: str
