# Design docs

## Outline

- Title the doc `# <Topic>: design`, with one italic line saying what the reader walks through.
- Sections, in order: Before you start (scope, parts, sources); The whole system on one page; Words we'll use (a glossary with one word per concept); parts split by who decides and when; Free choices (only what no player can see).
- Number the sections. State each fact once and cite it by section number.
- Write in present tense and state the design as fact. Write a decision's outcome as a rule or fact in every doc it touches, and leave out that it was decided or approved. Where evidence stops, set a rule and give its reason. Name things by role, not by class, function, field, file or engine.

## Values

- Write every constant, limit, threshold, bit width, ratio and cap as the number with its unit.
- Keep a JSON values ledger with each number's name, value, unit, text as written, source and section. The doc contains each as-written text.
- Give each formula its symbol definitions and a worked example with small numbers. State orderings and tie-breaks exactly, including whether comparisons are strict.

## Sources

- Use only the evidence kinds the user names. Earlier drafts set topic and scope, never facts or values.
- When sources disagree, use the one on the code path that runs. Record each gap as a design rule with its reason.

## Sibling docs

- Before writing sibling docs, give each shared fact one owner doc in an `ownership.md` table. The other doc mentions the fact in one line and names the owner.
- Check handoffs by reading. Pattern checks cannot see them.
