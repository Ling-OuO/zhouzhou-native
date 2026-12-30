import { readFileSync, readdirSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

function deepEqual(left, right) {
  if (Object.is(left, right)) return true;
  if (typeof left !== typeof right || left === null || right === null) return false;
  if (Array.isArray(left) || Array.isArray(right)) {
    if (!Array.isArray(left) || !Array.isArray(right) || left.length !== right.length) return false;
    return left.every((item, index) => deepEqual(item, right[index]));
  }
  if (typeof left === 'object') {
    const leftKeys = Object.keys(left);
    const rightKeys = Object.keys(right);
    if (leftKeys.length !== rightKeys.length) return false;
    return leftKeys.every((key) => Object.hasOwn(right, key) && deepEqual(left[key], right[key]));
  }
  return false;
}

function matchesType(expected, value) {
  switch (expected) {
    case 'null':
      return value === null;
    case 'boolean':
      return typeof value === 'boolean';
    case 'string':
      return typeof value === 'string';
    case 'number':
      return typeof value === 'number' && Number.isFinite(value);
    case 'integer':
      return typeof value === 'number' && Number.isInteger(value);
    case 'array':
      return Array.isArray(value);
    case 'object':
      return value !== null && typeof value === 'object' && !Array.isArray(value);
    default:
      throw new Error(`Unsupported schema type: ${expected}`);
  }
}

function resolveRef(rootSchema, ref) {
  if (!ref.startsWith('#/')) throw new Error(`Only local JSON pointers are supported: ${ref}`);
  return ref
    .slice(2)
    .split('/')
    .map((part) => part.replaceAll('~1', '/').replaceAll('~0', '~'))
    .reduce((current, part) => {
      if (current === null || typeof current !== 'object' || !Object.hasOwn(current, part)) {
        throw new Error(`Unresolvable schema reference: ${ref}`);
      }
      return current[part];
    }, rootSchema);
}

export function validateAgainstSchema(schema, value, rootSchema = schema, path = '$') {
  if (schema === true || schema === undefined) return [];
  if (schema === false) return [`${path}: schema is false`];

  if (schema.$ref) {
    return validateAgainstSchema(resolveRef(rootSchema, schema.$ref), value, rootSchema, path);
  }

  const errors = [];

  if (schema.type !== undefined) {
    const allowedTypes = Array.isArray(schema.type) ? schema.type : [schema.type];
    if (!allowedTypes.some((type) => matchesType(type, value))) {
      errors.push(`${path}: expected type ${allowedTypes.join(' | ')}`);
      return errors;
    }
  }

  if (schema.const !== undefined && !deepEqual(value, schema.const)) {
    errors.push(`${path}: expected constant ${JSON.stringify(schema.const)}`);
  }

  if (schema.enum !== undefined && !schema.enum.some((item) => deepEqual(value, item))) {
    errors.push(`${path}: value is not in enum`);
  }

  if (typeof value === 'string') {
    if (schema.minLength !== undefined && Array.from(value).length < schema.minLength) {
      errors.push(`${path}: string is shorter than ${schema.minLength}`);
    }
    if (schema.pattern !== undefined && !new RegExp(schema.pattern, 'u').test(value)) {
      errors.push(`${path}: string does not match /${schema.pattern}/`);
    }
  }

  if (typeof value === 'number' && schema.minimum !== undefined && value < schema.minimum) {
    errors.push(`${path}: number is less than ${schema.minimum}`);
  }

  if (value !== null && typeof value === 'object' && !Array.isArray(value)) {
    if (schema.required !== undefined) {
      for (const key of schema.required) {
        if (!Object.hasOwn(value, key)) errors.push(`${path}: missing required property "${key}"`);
      }
    }

    const properties = schema.properties ?? {};
    for (const [key, propertySchema] of Object.entries(properties)) {
      if (Object.hasOwn(value, key)) {
        errors.push(...validateAgainstSchema(propertySchema, value[key], rootSchema, `${path}.${key}`));
      }
    }

    if (schema.additionalProperties !== undefined) {
      for (const [key, propertyValue] of Object.entries(value)) {
        if (Object.hasOwn(properties, key)) continue;
        if (schema.additionalProperties === false) {
          errors.push(`${path}: unexpected property "${key}"`);
        } else if (typeof schema.additionalProperties === 'object') {
          errors.push(...validateAgainstSchema(schema.additionalProperties, propertyValue, rootSchema, `${path}.${key}`));
        }
      }
    }
  }

  if (schema.allOf !== undefined) {
    for (const branch of schema.allOf) {
      errors.push(...validateAgainstSchema(branch, value, rootSchema, path));
    }
  }

  if (schema.anyOf !== undefined) {
    const matches = schema.anyOf.filter((branch) => validateAgainstSchema(branch, value, rootSchema, path).length === 0);
    if (matches.length === 0) errors.push(`${path}: did not match any anyOf branch`);
  }

  if (schema.oneOf !== undefined) {
    let matches = 0;
    for (const branch of schema.oneOf) {
      if (validateAgainstSchema(branch, value, rootSchema, path).length === 0) matches += 1;
    }
    if (matches !== 1) errors.push(`${path}: matched ${matches} oneOf branches (expected exactly 1)`);
  }

  if (schema.if !== undefined) {
    const conditionMatches = validateAgainstSchema(schema.if, value, rootSchema, path).length === 0;
    if (conditionMatches && schema.then !== undefined) {
      errors.push(...validateAgainstSchema(schema.then, value, rootSchema, path));
    } else if (!conditionMatches && schema.else !== undefined) {
      errors.push(...validateAgainstSchema(schema.else, value, rootSchema, path));
    }
  }

  return errors;
}

function readJson(filePath) {
  try {
    return { value: JSON.parse(readFileSync(filePath, 'utf8')) };
  } catch (error) {
    return { error: `invalid JSON: ${error.message}` };
  }
}

function validateGroup(directory, schema, expectValid) {
  const failures = [];
  const files = readdirSync(directory)
    .filter((name) => name.endsWith('.json'))
    .sort();

  if (files.length === 0) {
    failures.push(`${directory}: no fixture files found`);
    return { count: 0, failures };
  }

  for (const name of files) {
    const filePath = join(directory, name);
    const parsed = readJson(filePath);
    if (parsed.error) {
      failures.push(`${name}: ${parsed.error}`);
      continue;
    }

    const errors = validateAgainstSchema(schema, parsed.value);
    const passed = errors.length === 0;
    if (expectValid && !passed) {
      failures.push(`${name}: expected valid, got ${errors[0]}`);
    } else if (!expectValid && passed) {
      failures.push(`${name}: expected invalid, but passed schema validation`);
    }
  }

  return { count: files.length, failures };
}

function main() {
  const here = dirname(fileURLToPath(import.meta.url));
  const schemaPath = resolve(here, '../../../schemas/danmaku-event-v1.json');
  const parsedSchema = readJson(schemaPath);
  if (parsedSchema.error) {
    console.error(`FAIL schema ${schemaPath}: ${parsedSchema.error}`);
    process.exitCode = 1;
    return;
  }

  const validResult = validateGroup(join(here, 'valid'), parsedSchema.value, true);
  const invalidResult = validateGroup(join(here, 'invalid'), parsedSchema.value, false);
  const failures = [...validResult.failures, ...invalidResult.failures];

  if (failures.length > 0) {
    for (const failure of failures) console.error(`FAIL ${failure}`);
    console.error(
      `FAILED: ${validResult.count + invalidResult.count - failures.length}/${validResult.count + invalidResult.count} fixtures matched expectations`,
    );
    process.exitCode = 1;
    return;
  }

  console.log(`PASS: ${validResult.count} valid fixtures accepted, ${invalidResult.count} invalid fixtures rejected`);
}

const entryPath = process.argv[1] ? resolve(process.argv[1]).toLowerCase() : '';
if (entryPath === fileURLToPath(import.meta.url).toLowerCase()) main();
