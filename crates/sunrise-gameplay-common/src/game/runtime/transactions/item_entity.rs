/// First writes to each field, independently: moving an item need not clone its stack.
#[derive(Default)]
pub struct KeptItemEntity {
    pub stack: Option<(ItemStack, u64)>,
    pub pickup_delay: Option<i32>,
    pub velocity: Option<Vec3>,
    pub target: Option<Option<[i32; 4]>>,
    pub age: Option<i32>,
    /// The body a merge emptied, with its attachment lifetime, as it was when it left.
    pub merged_away: Option<Box<sunrise_sim::entities::ItemEntity>>,
}

impl KeptItemEntity {
    /// Keeps the fields a merge of two stacks writes.
    pub fn keep_merged(&mut self, item: &sunrise_sim::entities::ItemEntity) {
        self.stack
            .get_or_insert_with(|| (item.stack.clone(), item.stack_revision));
        self.pickup_delay.get_or_insert(item.pickup_delay);
        self.age.get_or_insert(item.age);
    }

    pub(in crate::game) fn merge(&mut self, child: Self) {
        self.stack = self.stack.take().or(child.stack);
        self.pickup_delay = self.pickup_delay.or(child.pickup_delay);
        self.velocity = self.velocity.or(child.velocity);
        self.target = self.target.or(child.target);
        self.age = self.age.or(child.age);
        self.merged_away = self.merged_away.take().or(child.merged_away);
    }

    pub fn restore(self, item: &mut sunrise_sim::entities::ItemEntity) {
        if let Some((stack, revision)) = self.stack {
            item.stack = stack;
            item.stack_revision = revision;
        }
        if let Some(delay) = self.pickup_delay {
            item.pickup_delay = delay;
        }
        if let Some(target) = self.target {
            item.target = target;
        }
        if let Some(age) = self.age {
            item.age = age;
        }
    }
}
