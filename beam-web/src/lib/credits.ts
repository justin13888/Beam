/** Credits with each `id` once, where it first came, under every role its
 * credits name: whoever wrote and directed a film is credited once for each. */
export function foldRoles<T>(
	credits: { id: string; subject: T; role: string | null | undefined }[],
): { id: string; subject: T; roles: string[] }[] {
	const folded = new Map<string, { id: string; subject: T; roles: string[] }>();
	for (const { id, subject, role } of credits) {
		const credit = folded.get(id) ?? { id, subject, roles: [] };
		if (role && !credit.roles.includes(role)) credit.roles.push(role);
		folded.set(id, credit);
	}
	return [...folded.values()];
}
