
export function findDuplicateKeys(text: string): string[] {
  const seen: Map<string, number> = new Map();
  const duplicates: Set<string> = new Set();

  const contextStack: string[] = [];
  let expectingKey = false;
  let pendingKey: string | null = null;

  let i = 0;
  while (i < text.length) {
    const c = text[i];

    if (c === '"') {
      const start = i;
      i++;
      let inEscape = false;
      let strEnd = -1;

      while (i < text.length) {
        if (inEscape) {
          inEscape = false;
          i++;
          continue;
        }
        if (text[i] === '\\') {
          inEscape = true;
          i++;
          continue;
        }
        if (text[i] === '"') {
          strEnd = i;
          i++;
          break;
        }
        i++;
      }

      if (strEnd === -1) break;

      const str = text.slice(start + 1, strEnd);

      if (expectingKey) {
        let j = i;
        while (j < text.length && (text[j] === ' ' || text[j] === '\t' || text[j] === '\n' || text[j] === '\r')) {
          j++;
        }

        if (j < text.length && text[j] === ':') {
          const fullPath = contextStack.length > 0 
            ? `${contextStack.join('.')}.${str}`
            : str;

          const count = seen.get(fullPath) ?? 0;
          if (count === 1) {
            duplicates.add(fullPath);
          }
          seen.set(fullPath, count + 1);

          pendingKey = str;
          expectingKey = false;
          i = j + 1;
          continue;
        }
      }
    } else if (c === '{') {
      if (pendingKey !== null) {
        contextStack.push(pendingKey);
        pendingKey = null;
      }
      expectingKey = true;
      i++;
    } else if (c === '}') {
      contextStack.pop();
      pendingKey = null;
      expectingKey = false;
      i++;
    } else if (c === '[') {
      contextStack.push('[]');
      expectingKey = false;
      i++;
    } else if (c === ']') {
      contextStack.pop();
      i++;
    } else if (c === ':') {
      expectingKey = false;
      i++;
      continue;
    } else if (c === ',') {
      i++;
      while (i < text.length && (text[i] === ' ' || text[i] === '\t' || text[i] === '\n' || text[i] === '\r')) {
        i++;
      }

      if (contextStack.length === 0 || contextStack[contextStack.length - 1] !== '[]') {
        expectingKey = true;
        pendingKey = null;
      }
      continue;
    } else {
      i++;
    }
  }

  return Array.from(duplicates).sort();
}
