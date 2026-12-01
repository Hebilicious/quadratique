We use Quadratique for issues: every task is an issue there. Use the `quadratique` skill (`.agents/skills/quadratique/SKILL.md`) for anything about tasks.

## No code for earlier releases

Quadratique supports only its current release: people upgrade the command line, the server, the web app and the skill together. Never add code that detects, talks to, or imports from an earlier release: an older server or control version, an earlier file layout, or data a browser kept. The only upgrade paths are the store's schema migrations and `init` replacing an earlier skill text.

A change to the Quadratique skill (`apps/quadratique/skill/quadratique/SKILL.md`) passes the quiz in `apps/quadratique/skill/quiz.md` before review.
