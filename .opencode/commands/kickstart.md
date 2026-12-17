---
description: Execute an approved goal/kickstart through planner, implementer, and reviewer.
agent: orchestrator
subagent: false
---

Read the goal and kickstart document(s) named below from the current repository. Treat them as the authoritative scope and execution instructions.

$ARGUMENTS

Follow the orchestrator's milestone pipeline. Route each milestone to the appropriate named implementation tier, parallelize disjoint work within the six-child cap, await actual completion, batch verification and review, and push each commit to GitLab. Continue unless the goal defines a stop or approval gate. Do not re-plan an already approved implementation pipeline unnecessarily.
