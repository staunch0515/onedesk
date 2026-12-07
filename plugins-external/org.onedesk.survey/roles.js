// What the survey's kinds are in a book (`onedesk.book/1`, stage 6.5 §10.1, §10.3): the results book holds its tally
// and digest at the front and the responses, numbered as they came, after them.
export const ROLES = {
  kinds: [
    { kind: "form", role: "form", part: "body", single: false, container: false, numbering: "level" },
    { kind: "results", role: "book", part: "body", single: false, container: true, numbering: "none" },
    { kind: "tally", role: "tally", part: "front", single: true, container: false, numbering: "none" },
    { kind: "digest", role: "digest", part: "front", single: true, container: false, numbering: "none" },
    { kind: "response", role: "response", part: "body", single: false, container: false, numbering: "none" },
  ],
};
