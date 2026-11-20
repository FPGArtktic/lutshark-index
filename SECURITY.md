<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- SPDX-FileCopyrightText: 2026 Mateusz Okulanis -->

# Security policy

lutshark-index is used for security audits and processes hostile input:
the repositories it indexes may have been prepared by an attacker. The
full policy is in `docs/process/security-bugs.rst`; this is the short
version.

## Supported versions

lutshark-index is pre-1.0. Only the `main` branch is supported; security
fixes are made there and nowhere else.

## Reporting a vulnerability

**Do not report security vulnerabilities in public issues, pull requests
or discussions.**

Report them privately through GitHub Security Advisories: open
<https://github.com/FPGArtktic/lutshark-index>, go to the **Security**
tab and choose **Report a vulnerability**. If you cannot use GitHub,
contact a maintainer listed in `MAINTAINERS` and ask for a private
channel, without details in the first message.

Please include:

- the affected git commit (shown in the page footer and in
  `/api/v1/about`);
- the relevant configuration (auth mode, TLS, bind address), secrets
  removed;
- a minimal reproducer: an indexed file or repository, an HTTP request
  or a sequence of steps;
- the impact as you understand it, and how you want to be credited.

## In scope (examples)

- Tcl sandbox escape: indexed SDC/Tcl/QSF/`_hw.tcl` content that runs
  commands outside the allow-list, touches files outside the read-only
  source root, opens network connections, starts processes or escapes
  the time and memory limits.
- Authentication or authorisation bypass, session theft or fixation.
- Cross-site scripting or other injection through indexed content.
- Path traversal from indexed repositories (symbolic links, `include`
  directives, `..` components).
- TLS misconfiguration: weaker protocols or key exchange than
  documented, certificate handling errors.
- Network access at index or serve time; unbounded resource use from
  small inputs.

## Coordinated disclosure

The maintainers acknowledge the report, develop the fix privately and
keep you informed. The embargo lasts until a fix is available and at
most 90 days from the report, unless you agree otherwise. The advisory
is then published with credit to the reporter, unless you prefer to stay
anonymous.
