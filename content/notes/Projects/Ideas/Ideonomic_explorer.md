+++
authored_by = "Gemini Helium"
+++

## Abstract

A local-first infinite canvas for exploring Patrick Gunkel's [ideonomy](https://gracekind.net/writing/ideonomy/intro/) interactively with LLMs, treating ideas and reusable conceptual instruments ("organons") as first-class objects. It serves as a personal thinking tool that turns ideation into explicit, inspectable steps on a spatial surface with the human steering every branch.

<!-- more -->

## Implementation

The domain model centers on two primary objects—ideas and organons—connected by derivations. An idea is a structured subject with a title, description, and addressable properties, covering concepts, questions, or hypotheses. An organon is a reusable conceptual instrument with defined entries, meanings, and application rules; it can take structured forms such as lists, hierarchies, or matrices. The starter catalog stays compact, pairing a handful of general-purpose instruments (such as [*Generic Causes of Form*](https://ideonomy.mit.edu/divisions/forms/causes/) and *Types of Order*) with core transformations like generalizing, negating, and analogizing. Individual entries, branches, or matrix cells inside an organon are directly addressable as operator inputs and can be promoted into standalone ideas on demand.

The canvas supports a continuous exploratory loop from a single starting idea. The user applies an operator or organon to an object, selects an entry inside the result, and promotes useful outcomes into new ideas. Crossing two organons constructs their axes immediately and leaves each cell marked as unexamined until the user asks to interpret it. Node coordinates serve purely as presentation state, keeping layout, grouping, and branch growth under explicit user control.

Generated outputs appear beside the selection as bounded provisional candidates accompanied by their assumptions and mappings. The user can edit, accept, or discard each candidate individually; an operation may also report that it is *not applicable* or *inconclusive*. Accepted cards retain lightweight provenance links to their exact inputs, selected elements, and operator. Starting with a small catalog keeps the interface tractable, allowing new operators, organons, and history features to follow real use.

The domain logic lives in a standalone, UI-agnostic library of immutable serializable values, typed operators, and stable element identifiers. It receives an injected generation interface, allowing deterministic steps—such as crossing axes or promoting entries—to run directly. A static web application wraps this library with the canvas, focused editors, and local persistence, sending inference requests straight to a user-supplied API key or a local OpenAI-compatible endpoint.

## Prior art

- [Grace Kind's introduction to ideonomy](https://gracekind.net/writing/ideonomy/intro/): Surveys Gunkel's "science of ideas," organons as tools for thought, and why LLMs make evaluating large idea spaces and cross-domain links practical.
- [Negation in Ideonomy](https://gracekind.net/writing/ideonomy/negation/) and [Sensory Transducers](https://gracekind.net/writing/sensorytransducers/): Grace Kind's worked examples of applying an ideonomic operator and crossing dimensions in a matrix to spot missing combinations.
- [Patrick Gunkel's MIT archive](https://ideonomy.mit.edu/intro.html): Primary introduction to ideonomy and its thematic volumes, along with his [thematic divisions](https://ideonomy.mit.edu/division.html), [Causes of Forms](https://ideonomy.mit.edu/divisions/forms/causes/), and [notes on navigable interfaces](https://ideonomy.mit.edu/dreams.html).
- [Swedish Morphological Society](https://www.swemorph.com/): Documents Fritz Zwicky's General Morphological Analysis, a precursor for structuring and exploring multi-dimensional, non-quantifiable problem spaces.
- [Infinite Craft](https://en.wikipedia.org/wiki/Infinite_Craft): Neal Agarwal's web sandbox game where players combine pairs of LLM-generated concepts and collect results in a searchable sidebar; an inspiration for the playful, tactile recombination UX, extended here with typed operators, reusable organons, and explicit provenance.

## Appendix: starter set

These tables sketch a concrete starter catalog adapted from Gunkel's themes for modern use; *Generic Causes of Form* corresponds directly to the archived [Causes of Forms](https://ideonomy.mit.edu/divisions/forms/causes/) page, while the remaining instruments are modern adaptations.

### Organons

| Instrument | Purpose |
| --- | --- |
| [Generic Causes of Form](https://ideonomy.mit.edu/divisions/forms/causes/) | Overlapping mechanisms that produce, stabilize, or alter structure. |
| Types of Order | Nonexclusive organizing principles for arranging elements. |
| Generic Relations | Relation patterns with criteria and application protocols. |
| Forms of Change | Qualified transformation patterns. |
| Paths and Transitions | Path patterns covering ordering, gates, and reversibility. |
| Parts, Wholes, and Functions | Functional roles that components can share. |
| Alternatives and Oppositions | Distinct logical and semantic contrasts. |
| Dimensions of Variation | Typed axes with sample values and dependency notes. |
| Limits and Impossibilities | Constraint categories and investigation protocols. |
| Causes and Consequences | Causal roles for hypothetical explanations. |
| Forms of Coordination | Overlapping mechanisms of joint activity. |
| Patterns of Third Possibilities | Reframing patterns subject to logical limits. |

### Idea operators

#### Abstraction

| Operator | Intent |
| --- | --- |
| Generalize | Find broader classes containing the selected concept. |
| Specialize | Derive concrete subtypes under added constraints. |
| Reframe | Place the subject in another conceptual space. |

#### Transformation

| Operator | Intent |
| --- | --- |
| Decompose | Extract parts, roles, or assumptions for separate transformation. |
| Substitute | Replace a chosen component while preserving the rest. |
| Negate | Create opposites by negating a defining property. |
| Exaggerate | Push a property toward an extreme to expose constraints. |
| Permute | Rearrange roles, events, or components. |

#### Synthesis

| Operator | Intent |
| --- | --- |
| Combine | Synthesize two ideas into a third concept. |
| Analogize | Transfer relational structure from one domain to another. |
| Negative Analogy | Find informative breakdowns in an existing analogy. |

#### Structural

| Operator | Intent |
| --- | --- |
| Find Dimensions | Identify axes spanning a local space of variations. |
| Enumerate Types | Build an explicit classification of plausible forms. |
| Complete Possibility Space | Identify missing cases in a bounded collection. |
| Find Boundaries | Locate where a concept or mechanism ceases to hold. |

#### Ideonomic

| Operator | Intent |
| --- | --- |
| Find Tertium Quid | Find third possibilities beyond an assumed dichotomy. |
| Transpose Scale | Re-express a concept at another spatial, temporal, or social scale. |
| Find Invariants | Identify properties preserved or broken across transformations. |

### Organon operations

| Operation | Intent |
| --- | --- |
| Apply / Reapply Organon | Interpret a target idea through selected entries of an instrument. |
| Cross Organons | Build a matrix from two instruments and interpret cells on demand. |
| Extract Organon Shell | Abstract a domain-specific organon into reusable generic roles. |
| Complete / Critique Organon | Propose reviewed additions, removals, or reorganizations. |
