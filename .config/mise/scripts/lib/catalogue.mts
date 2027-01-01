// The message catalogues of the scripts. A script defines its messages in one block, with
// `const t = catalogue({ noWrite: "can't write {{path}}: {{reason}}" })`, and gets the text
// of a message with `t("noWrite", { path, reason })`. The type check rejects an unknown
// key, and a missing, misspelt, or superfluous placeholder. The module imports nothing, so
// a script can use it before any package is installed.

// The names of the placeholders in a text.
type Placeholders<Text extends string> = Text extends `${string}{{${infer Name}}}${infer Rest}`
  ? Name | Placeholders<Rest>
  : never;

// The arguments after a key: a value for each placeholder of the key's text, or nothing.
type Values<Text extends string> = [Placeholders<Text>] extends [never]
  ? []
  : [values: Record<Placeholders<Text>, string | number>];

// Refuses a text without a string literal type, such as one built with `+` or a template
// literal with a `string` value inside it, because the types can't read its placeholders.
// `Partial` changes a record only where the record's key has a string literal type.
type Literals<Texts extends Record<string, string>> = {
  [Key in keyof Texts]: Partial<Record<Texts[Key], unknown>> extends Record<Texts[Key], unknown>
    ? never
    : Texts[Key];
};

// The function that returns the message of a key, with each placeholder replaced by its
// value.
export function catalogue<const Texts extends Record<string, string>>(
  texts: Texts & Literals<Texts>,
): <Key extends keyof Texts>(key: Key, ...values: Values<Texts[Key]>) => string {
  return (key, ...[values]) => {
    const byName: Record<string, string | number> = { ...values };
    return texts[key].replaceAll(/\{\{(.+?)\}\}/g, (_, name: string) => String(byName[name]));
  };
}
