# MyMark Contributing Guide

Thank you for your interest in contributing to MyMark. Before submitting your contribution, please take a moment to read the following guidelines.

## Philosophy

Our philosophy is to keep things clean, clear, and minimal.

MyMark is constantly evolving, and we want these improvements to stay aligned with this philosophy. For example, the sidebar and tabs provide useful functionality without distracting users, while keeping the default interface clean and minimal.

## The One Rule

**You must understand the code you submit.** If you cannot explain what your changes do and how they interact with the rest of the system, your PR will be closed.

Using AI to write code is fine. Submitting AI-generated code that you do not understand is not.

If you use an agent, run it from the repository root directory so that it can automatically pick up `AGENTS.md`. Your agent must follow the rules and guidelines in that file.

## Issue and PR Guidelines

Before opening an Issue or PR, please search for similar Issues and PRs first. Follow the templates in `.github/ISSUE_TEMPLATE/` and `.github/PULL_REQUEST_TEMPLATE.md` when submitting them.

Issues and PRs should follow the single-purpose principle: **one Issue should address one problem, and one PR should fix one issue or a set of closely related changes.**

When submitting a PR, please keep the following in mind:

- Reference the related Issue in the PR description.
- Follow `.github/COMMENTING-GUIDELINES.md`.
- Ensure all tests pass (`pnpm run test:unit`, `cargo test`, `pnpm run test:e2e`).
- Run `pnpm run lint` and `pnpm run typecheck`.
