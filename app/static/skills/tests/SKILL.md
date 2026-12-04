---
name: tests
description: Write focused tests for code in the open workspace (or an attached file) that cover its edge cases and failure paths.
---

Write tests for the code. When a workspace is open, read the implementation and its existing test module from disk at the paths you need; never ask the user to paste a file that is already in the workspace.

1. Identify the public behaviour worth pinning: the inputs callers actually pass and the outputs they check.
2. Write the smallest test set that would catch a real regression — happy path, boundaries, and every error branch the code can take.
3. Use the project's existing test framework and naming style. If none is visible, use the standard library of the language with plain `assert`.
4. Each test states its expectation in the name: what is arranged, what is acted on, what must be true after.
5. No mocking unless the dependency is genuinely unavailable in the test environment; say which tests need setup the reader must run.

Return tests as a complete file or a block ready to apply, and name the command that runs them. If you did not run the command, say so instead of claiming the tests pass.
