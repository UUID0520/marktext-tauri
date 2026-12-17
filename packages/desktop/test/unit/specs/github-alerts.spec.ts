import { describe, expect, it } from 'vitest'

import defaultPreferences from '../../../static/preference.json'
import schema from '@shared/preferences/schema.json'

describe('GitHub Alerts application integration', () => {
  it('keeps the migration allowlist and schema defaults consistent', () => {
    expect(defaultPreferences.githubAlerts).toBe(false)
    expect(schema.githubAlerts.default).toBe(false)
  })
})
