mod private {
    pub trait Sealed {}
}

/// A fixed schema of one to eight components, expressed as a tuple.
///
/// Sealed so the table can rely on all columns changing length together.
/// No component traits, ownership conversions or runtime type lookups are required.
pub trait Bundle: private::Sealed + Sized {
    /// Shared references to one row, in tuple order.
    type Ref<'a>
    where
        Self: 'a;
    /// Exclusive references to one row, in tuple order.
    type Mut<'a>
    where
        Self: 'a;
    /// One contiguous slice per component.
    type Slices<'a>
    where
        Self: 'a;
    /// Disjoint, length-preserving access to the component columns.
    type SlicesMut<'a>
    where
        Self: 'a;

    #[doc(hidden)]
    type Storage: Default;
    #[doc(hidden)]
    fn capacity(columns: &Self::Storage) -> usize;
    #[doc(hidden)]
    fn reserve(columns: &mut Self::Storage, additional: usize);
    #[doc(hidden)]
    fn push(columns: &mut Self::Storage, row: Self);
    #[doc(hidden)]
    fn swap_remove(columns: &mut Self::Storage, index: usize) -> Self;
    #[doc(hidden)]
    fn row(columns: &Self::Storage, index: usize) -> Self::Ref<'_>;
    #[doc(hidden)]
    fn row_mut(columns: &mut Self::Storage, index: usize) -> Self::Mut<'_>;
    #[doc(hidden)]
    fn slices(columns: &Self::Storage) -> Self::Slices<'_>;
    #[doc(hidden)]
    fn slices_mut(columns: &mut Self::Storage) -> Self::SlicesMut<'_>;
}

macro_rules! bundle {
    ($($ty:ident:$i:tt),+) => {
        impl<$($ty),+> private::Sealed for ($($ty,)+) {}

        impl<$($ty),+> Bundle for ($($ty,)+) {
            type Ref<'a> = ($(&'a $ty,)+) where Self: 'a;
            type Mut<'a> = ($(&'a mut $ty,)+) where Self: 'a;
            type Slices<'a> = ($(&'a [$ty],)+) where Self: 'a;
            type SlicesMut<'a> = ($(&'a mut [$ty],)+) where Self: 'a;
            type Storage = ($(Vec<$ty>,)+);

            fn capacity(columns: &Self::Storage) -> usize {
                usize::MAX$(.min(columns.$i.capacity()))+
            }

            fn reserve(columns: &mut Self::Storage, additional: usize) {
                $(columns.$i.reserve(additional);)+
            }

            fn push(columns: &mut Self::Storage, row: Self) {
                $(columns.$i.push(row.$i);)+
            }

            fn swap_remove(columns: &mut Self::Storage, index: usize) -> Self {
                ($(columns.$i.swap_remove(index),)+)
            }

            fn row(columns: &Self::Storage, index: usize) -> Self::Ref<'_> {
                ($(&columns.$i[index],)+)
            }

            fn row_mut(columns: &mut Self::Storage, index: usize) -> Self::Mut<'_> {
                ($(&mut columns.$i[index],)+)
            }

            fn slices(columns: &Self::Storage) -> Self::Slices<'_> {
                ($(columns.$i.as_slice(),)+)
            }

            fn slices_mut(columns: &mut Self::Storage) -> Self::SlicesMut<'_> {
                ($(columns.$i.as_mut_slice(),)+)
            }
        }
    };
}

bundle!(A:0);
bundle!(A:0, B:1);
bundle!(A:0, B:1, C:2);
bundle!(A:0, B:1, C:2, D:3);
bundle!(A:0, B:1, C:2, D:3, E:4);
bundle!(A:0, B:1, C:2, D:3, E:4, F:5);
bundle!(A:0, B:1, C:2, D:3, E:4, F:5, G:6);
bundle!(A:0, B:1, C:2, D:3, E:4, F:5, G:6, H:7);
