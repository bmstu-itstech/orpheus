# Участие в разработке

Полные правила — в [`CONTRIBUTING.md`](https://github.com/bmstu-itstech/orpheus/blob/main/CONTRIBUTING.md)
в корне репозитория. Коротко:

- работа через небольшие PR (ориентир ≤ 400 строк диффа), Conventional Commits;
- ID требований ТЗ (`AUD-12`, `ARC-17`, …) — в именах тестов, коммитах и описаниях PR;
- сначала тесты; перед PR — `cargo xtask check`;
- новая зависимость или архитектурное решение — только с ADR в
  [`docs/adr/`](https://github.com/bmstu-itstech/orpheus/tree/main/docs/adr)
  (шаблон `0000-template.md`);
- правила зависимостей между crate'ами проверяет `cargo xtask check-deps` (см.
  [Архитектура](architecture.md)).

Сборка из исходников: `cargo xtask bootstrap` (проверка зависимостей), затем
`cargo xtask build` и `cargo xtask run`, или одной командой `scripts/build.sh`
(`scripts\build.ps1` на Windows).
