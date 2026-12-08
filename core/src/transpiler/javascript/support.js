class SenaError extends Error { }

  const senaCurry = (f) => {
  const curried = (expectedLength, args) => ((...rest) => {
    if (rest.length === 0 || expectedLength === 0) {
      throw new SenaError(`Arguments cannot be empty for function ${f.name}`);
    }

    if (rest.length === expectedLength) {
      return f(...args, ...rest);
    }

    if (rest.length > expectedLength) {
      throw new SenaError(`Too many arguments for function ${f.name}`);
    }

    return curried(expectedLength - rest.length, [...args, ...rest])
  });

  return curried(f.length, []);
}

const createSenaType = (tag) => ({ type_tag: tag })
const createSenaValue = (tag, value) => ({ value_tag: tag, value })

const [SenaKind, SenaString, SenaInt, SenaBool, SenaChar] = ["Kind", "String", "Int", "Bool", "Char"].map(createSenaType)

const print = console.log
const get_timestamp = () => new Date().getTime() / 1000
const concat = (a, b) => `${a}${b}`
